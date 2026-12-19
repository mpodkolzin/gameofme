//! Energy and starvation (design 07, section 12), through the public API only.
//!
//! The hand-placed cases use a zero matrix with `r_repel = 0`, so no particle feels a force,
//! and a timestep of 1/64, a power of two: with a drain of 1 per second a step takes exactly
//! 1/64 of energy and the arithmetic of a case can be checked by hand, bit for bit.
//!
//! A particle starts with its colour's `initial` energy times a fraction that depends on its
//! index, so a case that needs a known starting energy reads it from the simulation at step
//! 0. An energy a particle gets later (after a conversion or a starvation) is exactly the
//! `initial` of its new colour.

use gameofme_sim::{
    AllPairs, Conversion, ConversionSet, EnergySet, NeighbourSearch, Params, Particles, Rng,
    RuleSet, SimError, Simulation, Vec2, World, colour_counts, mean_energy,
};

/// The timestep of the hand-placed cases. A power of two: see the header.
const DT: f32 = 1.0 / 64.0;

/// The timestep of the runs from a seed: the default of the app and of the runner.
const RUN_DT: f32 = 1.0 / 60.0;

const PREDATOR: u8 = 0;
const PREY: u8 = 1;
const GRASS: u8 = 2;

fn rule(by: usize, from: usize, to: usize, probability: f32, gain: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain,
    }
}

fn energy(initial: &[f32], drain: &[f32], starve_to: &[usize]) -> EnergySet {
    EnergySet::new(initial.to_vec(), drain.to_vec(), starve_to.to_vec()).unwrap()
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

/// Colours that exert no force on each other, with this energy table and these conversions
/// inside a contact radius of 3. The colour count is the table's length.
fn forceless(table: EnergySet, rules: Vec<Conversion>) -> RuleSet {
    let colours = table.initial().len();
    let with_energy = RuleSet::new(colours, vec![0.0; colours * colours], quiet_params())
        .unwrap()
        .with_energy(Some(table))
        .unwrap();
    if rules.is_empty() {
        return with_energy;
    }
    with_energy
        .with_conversions(Some(ConversionSet::new(3.0, rules).unwrap()))
        .unwrap()
}

/// A 100 x 100 world.
fn world() -> World {
    World::new(100.0, 100.0).unwrap()
}

/// Particles at rest on the line `y = 50` at these `x`, with these colours.
fn on_a_line(xs: &[f32], colours: &[u8]) -> Particles {
    let positions: Vec<Vec2> = xs.iter().map(|&x| Vec2::new(x, 50.0)).collect();
    let velocities = vec![Vec2::ZERO; positions.len()];
    Particles::new(positions, velocities, colours.to_vec()).unwrap()
}

/// A simulation of the hand-placed cases: the 100 x 100 world and a timestep of 1/64.
fn placed(rules: RuleSet, xs: &[f32], colours: &[u8]) -> Simulation {
    Simulation::new(world(), rules, on_a_line(xs, colours), DT).unwrap()
}

fn energy_bits(particles: &Particles) -> Vec<u32> {
    particles.energy().iter().map(|e| e.to_bits()).collect()
}

fn motion_bits(particles: &Particles) -> Vec<u32> {
    particles
        .positions()
        .iter()
        .chain(particles.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .collect()
}

/// The spawn fraction of a particle index by the arithmetic of the design (section 12.1),
/// written out here so it does not call the code under test: one minus the top 24 bits of
/// one SplitMix64 round of `"energy01" ^ index`, scaled to `[0, 1)`.
fn reference_fraction(index: usize) -> f32 {
    let tag = u64::from_be_bytes(*b"energy01");
    let mut z = (tag ^ index as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    1.0 - (z >> 40) as f32 / 16_777_216.0
}

/// The energy every particle must have at the start of a run under this table.
fn spawn_energy_bits(particles: &Particles, table: &EnergySet) -> Vec<u32> {
    particles
        .colours()
        .iter()
        .enumerate()
        .map(|(index, &colour)| {
            (table.initial()[colour as usize] * reference_fraction(index)).to_bits()
        })
        .collect()
}

/// The table of the food chain: a predator lives 3 seconds unfed and starves into grass,
/// grass turns into prey after 6 seconds, and prey has no energy of its own.
fn chain_table() -> EnergySet {
    energy(&[3.0, 0.0, 6.0], &[1.0, 0.0, 1.0], &[2, 1, 1])
}

/// The food chain on a random 3 x 3 matrix: predators (0) turn prey (1) into predators
/// inside a radius of 25 and gain 1.5.
fn chain_rules(matrix_seed: u64, probability: f32) -> RuleSet {
    let eat = ConversionSet::new(25.0, vec![rule(0, 1, 0, probability, 1.5)]).unwrap();
    RuleSet::random(3, Params::default(), &mut Rng::new(matrix_seed))
        .unwrap()
        .with_energy(Some(chain_table()))
        .unwrap()
        .with_conversions(Some(eat))
        .unwrap()
}

fn chain_world() -> World {
    World::new(500.0, 400.0).unwrap()
}

/// 300 particles of the food chain in a 500 x 400 world, from a seed.
fn chain_sim(seed: u64, probability: f32) -> Simulation {
    Simulation::from_seed(
        chain_world(),
        chain_rules(seed, probability),
        300,
        RUN_DT,
        seed,
    )
    .unwrap()
}

/// The all-pairs twin of [`chain_sim`].
fn chain_sim_all_pairs(seed: u64, probability: f32) -> Simulation<AllPairs> {
    let world = chain_world();
    let particles = Particles::spawn_uniform(&world, 300, 3, &mut Rng::new(seed)).unwrap();
    Simulation::with_search(
        world,
        chain_rules(seed, probability),
        particles,
        RUN_DT,
        AllPairs::default(),
    )
    .unwrap()
    .with_chance_seed(seed)
}

fn assert_same_state<A: NeighbourSearch, B: NeighbourSearch>(
    a: &Simulation<A>,
    b: &Simulation<B>,
    context: &str,
) {
    assert_eq!(
        motion_bits(a.particles()),
        motion_bits(b.particles()),
        "positions and velocities, {context}"
    );
    assert_eq!(
        a.particles().colours(),
        b.particles().colours(),
        "colours, {context}"
    );
    assert_eq!(
        energy_bits(a.particles()),
        energy_bits(b.particles()),
        "energies, {context}"
    );
    assert_eq!(a.converted(), b.converted(), "converted, {context}");
    assert_eq!(a.starved(), b.starved(), "starved, {context}");
}

// ----- the two searches, and determinism -----

#[test]
fn grid_and_all_pairs_agree_bit_for_bit_with_energy() {
    for (probability, seed) in [(1.0, 11), (0.3, 12), (0.0, 13)] {
        let mut grid = chain_sim(seed, probability);
        let mut all_pairs = chain_sim_all_pairs(seed, probability);
        assert_eq!(grid.particles().energy().len(), 300);
        assert_same_state(&grid, &all_pairs, &format!("p {probability}, step 0"));
        for step in 1..=500 {
            grid.step();
            all_pairs.step();
            assert_same_state(&grid, &all_pairs, &format!("p {probability}, step {step}"));
        }
        // The run exercised what it compares: 500 steps are 8.3 seconds, longer than a
        // predator's 3 and grass's 6, so particles starved, and with a positive probability
        // predators ate.
        assert!(grid.starved() > 100, "p {probability}: {}", grid.starved());
        if probability > 0.0 {
            assert!(
                grid.converted() > 20,
                "p {probability}: {}",
                grid.converted()
            );
        } else {
            assert_eq!(grid.converted(), 0);
        }
        assert!(grid.particles().energy().iter().all(|e| e.is_finite()));
    }
}

#[test]
fn the_same_seed_gives_the_same_state_and_the_particle_count_is_constant() {
    let mut a = chain_sim(5, 0.3);
    let mut b = chain_sim(5, 0.3);
    let mut other = chain_sim(6, 0.3);
    for step in 1..=300 {
        a.step();
        b.step();
        other.step();
        assert_eq!(a.particles().len(), 300, "step {step}");
        assert_eq!(a.particles().energy().len(), 300, "step {step}");
        assert_eq!(a.particles().colours().len(), 300, "step {step}");
        let counts = colour_counts(a.particles(), 3);
        assert_eq!(counts.iter().sum::<u32>(), 300, "step {step}: {counts:?}");
    }
    assert_same_state(&a, &b, "the same seed");
    assert_eq!(a.particles(), b.particles());
    assert!(a.converted() > 0 && a.starved() > 0);
    assert_ne!(energy_bits(a.particles()), energy_bits(other.particles()));
    assert_ne!(a.particles().colours(), other.particles().colours());
}

#[test]
fn a_clone_continues_exactly_as_the_original() {
    let mut original = chain_sim(8, 0.3);
    for _ in 0..120 {
        original.step();
    }
    let mut copy = original.clone();
    for _ in 0..120 {
        original.step();
        copy.step();
    }
    assert_same_state(&original, &copy, "240 steps, cloned at 120");
}

// ----- spawn energy -----

#[test]
fn spawn_energy_is_the_initial_of_the_colour_times_the_index_fraction() {
    let table = chain_table();
    let grid = chain_sim(21, 0.3);
    let all_pairs = chain_sim_all_pairs(21, 0.3);
    let expected = spawn_energy_bits(grid.particles(), &table);
    assert_eq!(energy_bits(grid.particles()), expected);
    assert_eq!(energy_bits(all_pairs.particles()), expected);

    let particles = grid.particles();
    let mut seen = [false; 3];
    for (index, (&colour, &level)) in particles
        .colours()
        .iter()
        .zip(particles.energy())
        .enumerate()
    {
        seen[colour as usize] = true;
        let initial = table.initial()[colour as usize];
        if colour == PREY {
            assert_eq!(level.to_bits(), 0.0_f32.to_bits(), "particle {index}");
        } else {
            assert!(
                level > 0.0 && level <= initial,
                "particle {index} of colour {colour} starts with {level}"
            );
        }
    }
    assert_eq!(seen, [true; 3]);

    // Staggered: the predators do not share one starting energy.
    let predators: Vec<u32> = particles
        .colours()
        .iter()
        .zip(particles.energy())
        .filter(|(colour, _)| **colour == PREDATOR)
        .map(|(_, level)| level.to_bits())
        .collect();
    let mut distinct = predators.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(predators.len() > 50 && distinct.len() == predators.len());
}

#[test]
fn spawn_energy_depends_on_the_index_and_the_colour_and_not_on_the_seed_or_the_place() {
    let table = energy(&[3.0, 5.0], &[1.0, 1.0], &[1, 0]);
    let rules = forceless(table.clone(), vec![]);
    let a = placed(rules.clone(), &[10.0, 20.0, 30.0], &[0, 1, 0]);
    let b = Simulation::new(
        world(),
        rules.clone(),
        on_a_line(&[70.0, 5.0, 44.0], &[0, 1, 0]),
        RUN_DT,
    )
    .unwrap()
    .with_chance_seed(99);
    assert_eq!(energy_bits(a.particles()), energy_bits(b.particles()));
    assert_eq!(
        energy_bits(a.particles()),
        vec![
            (3.0 * reference_fraction(0)).to_bits(),
            (5.0 * reference_fraction(1)).to_bits(),
            (3.0 * reference_fraction(2)).to_bits(),
        ]
    );
    // The pinned fractions of the first three indices (see `rng.rs`), so this file does
    // not rest on its own copy of the arithmetic alone.
    assert_eq!(reference_fraction(0).to_bits(), 0x3F6D_13EC);
    assert_eq!(reference_fraction(1).to_bits(), 0x3E8B_376C);
    assert_eq!(reference_fraction(2).to_bits(), 0x3F0A_DD0C);
}

#[test]
fn particles_have_no_energy_outside_a_simulation_or_without_energy_rules() {
    let loose = on_a_line(&[10.0, 20.0], &[0, 1]);
    assert!(loose.energy().is_empty());
    let spawned = Particles::spawn_uniform(&world(), 50, 3, &mut Rng::new(1)).unwrap();
    assert!(spawned.energy().is_empty());

    // Conversions without energy rules: a converting run never has energies or starvations.
    let cycle = ConversionSet::new(
        25.0,
        vec![
            rule(0, 1, 0, 0.3, 0.0),
            rule(1, 2, 1, 0.3, 0.0),
            rule(2, 0, 2, 0.3, 0.0),
        ],
    )
    .unwrap();
    let rules = RuleSet::random(3, Params::default(), &mut Rng::new(3))
        .unwrap()
        .with_conversions(Some(cycle))
        .unwrap();
    let mut sim = Simulation::from_seed(chain_world(), rules, 300, RUN_DT, 3).unwrap();
    assert!(sim.particles().energy().is_empty());
    let mut changes = 0_u64;
    for _ in 0..300 {
        let before = sim.particles().colours().to_vec();
        sim.step();
        assert!(sim.particles().energy().is_empty());
        changes += before
            .iter()
            .zip(sim.particles().colours())
            .filter(|(old, new)| old != new)
            .count() as u64;
    }
    assert_eq!(sim.starved(), 0);
    // Without energy rules every colour change is a conversion, and they are counted too.
    assert!(changes > 100, "{changes}");
    assert_eq!(sim.converted(), changes);
    assert_eq!(mean_energy(sim.particles(), 3), vec![0.0; 3]);
}

#[test]
fn construction_overwrites_the_energy_that_particles_carry() {
    let mut run = chain_sim(31, 0.3);
    for _ in 0..200 {
        run.step();
    }
    let carried = run.particles().clone();
    let table = chain_table();
    // After 200 steps the energies are no longer the spawn energies.
    assert_ne!(energy_bits(&carried), spawn_energy_bits(&carried, &table));

    // Another table: spawn energy under that table, from the colours the particles have.
    let other = energy(&[10.0, 20.0, 30.0], &[0.0; 3], &[0, 1, 2]);
    let rules = RuleSet::new(3, vec![0.0; 9], Params::default())
        .unwrap()
        .with_energy(Some(other.clone()))
        .unwrap();
    let rebuilt = Simulation::new(chain_world(), rules, carried.clone(), RUN_DT).unwrap();
    assert_eq!(
        energy_bits(rebuilt.particles()),
        spawn_energy_bits(&carried, &other)
    );
    assert_eq!(rebuilt.particles().colours(), carried.colours());
    assert_eq!((rebuilt.converted(), rebuilt.starved()), (0, 0));

    // The same rules: spawn energy again, not the carried energy.
    let again =
        Simulation::new(chain_world(), run.rules().clone(), carried.clone(), RUN_DT).unwrap();
    assert_eq!(
        energy_bits(again.particles()),
        spawn_energy_bits(&carried, &table)
    );

    // No table: the carried energy is dropped, with either search.
    let plain = RuleSet::new(3, vec![0.0; 9], Params::default()).unwrap();
    let bare = Simulation::new(chain_world(), plain.clone(), carried.clone(), RUN_DT).unwrap();
    assert!(bare.particles().energy().is_empty());
    let bare = Simulation::with_search(chain_world(), plain, carried, RUN_DT, AllPairs::default())
        .unwrap();
    assert!(bare.particles().energy().is_empty());
}

// ----- hand-placed cases -----

#[test]
fn two_prey_eaten_by_one_predator_in_a_step_credit_twice() {
    let rules = forceless(chain_table(), vec![rule(0, 1, 0, 1.0, 1.5)]);
    // The predator is 2 from each prey; the prey are 4 apart.
    let mut sim = placed(rules, &[48.0, 50.0, 52.0], &[PREY, PREDATOR, PREY]);
    let start = sim.particles().energy()[1];
    assert_eq!(start.to_bits(), (3.0 * reference_fraction(1)).to_bits());
    sim.step();

    assert_eq!(sim.particles().colours(), &[PREDATOR; 3]);
    // Credited in ascending prey index, then drained for one step.
    let expected = ((start + 1.5) + 1.5) - 1.0 * DT;
    assert_eq!(sim.particles().energy()[1].to_bits(), expected.to_bits());
    assert!(sim.particles().energy()[1] > start + 2.9);
    // The converted prey start as predators with exactly the initial energy, undrained.
    assert_eq!(sim.particles().energy()[0].to_bits(), 3.0_f32.to_bits());
    assert_eq!(sim.particles().energy()[2].to_bits(), 3.0_f32.to_bits());
    assert_eq!(sim.converted(), 2);
    assert_eq!(sim.starved(), 0);

    // One prey credits once.
    let rules = forceless(chain_table(), vec![rule(0, 1, 0, 1.0, 1.5)]);
    let mut single = placed(rules, &[80.0, 50.0, 52.0], &[PREY, PREDATOR, PREY]);
    single.step();
    assert_eq!(single.particles().colours(), &[PREY, PREDATOR, PREDATOR]);
    let expected = (start + 1.5) - 1.0 * DT;
    assert_eq!(single.particles().energy()[1].to_bits(), expected.to_bits());
    assert_eq!(single.converted(), 1);
}

#[test]
fn a_predator_that_eats_on_its_last_energy_survives() {
    // A predator loses 100 / 64 = 1.5625 in a step and starts with at most 1: unfed, it
    // starves in the first step.
    let table = || energy(&[1.0, 0.0, 6.0], &[100.0, 0.0, 1.0], &[2, 1, 1]);
    let rules = || forceless(table(), vec![rule(0, 1, 0, 1.0, 5.0)]);

    let mut fed = placed(rules(), &[50.0, 52.0], &[PREDATOR, PREY]);
    let start = fed.particles().energy()[0];
    assert!(start > 0.0 && start <= 1.0);
    assert!(start - 100.0 * DT < 0.0, "the drain alone would starve it");
    fed.step();
    assert_eq!(fed.particles().colours(), &[PREDATOR, PREDATOR]);
    let expected = (start + 5.0) - 100.0 * DT;
    assert!(expected > 0.0);
    assert_eq!(fed.particles().energy()[0].to_bits(), expected.to_bits());
    assert_eq!(fed.particles().energy()[1].to_bits(), 1.0_f32.to_bits());
    assert_eq!((fed.converted(), fed.starved()), (1, 0));

    // The control: the prey is out of reach, and the predator becomes grass.
    let mut unfed = placed(rules(), &[50.0, 80.0], &[PREDATOR, PREY]);
    unfed.step();
    assert_eq!(unfed.particles().colours(), &[GRASS, PREY]);
    assert_eq!(unfed.particles().energy()[0].to_bits(), 6.0_f32.to_bits());
    assert_eq!((unfed.converted(), unfed.starved()), (0, 1));
}

#[test]
fn converted_and_due_to_starve_in_one_step_ends_as_the_conversion() {
    // Here the prey is the colour on its last energy: it loses 1.5625 of at most 1 and
    // would turn into grass. The predator has no drain.
    let table = || energy(&[3.0, 1.0, 6.0], &[0.0, 100.0, 0.0], &[0, 2, 2]);
    let rules = || forceless(table(), vec![rule(0, 1, 0, 1.0, 0.0)]);

    let mut sim = placed(rules(), &[50.0, 52.0], &[PREDATOR, PREY]);
    let predator_start = sim.particles().energy()[0];
    sim.step();
    assert_eq!(sim.particles().colours(), &[PREDATOR, PREDATOR]);
    assert_eq!(sim.particles().energy()[1].to_bits(), 3.0_f32.to_bits());
    assert_eq!(
        sim.particles().energy()[0].to_bits(),
        predator_start.to_bits()
    );
    assert_eq!((sim.converted(), sim.starved()), (1, 0));

    // The control: out of reach, the prey starves into grass and that is counted.
    let mut apart = placed(rules(), &[50.0, 80.0], &[PREDATOR, PREY]);
    apart.step();
    assert_eq!(apart.particles().colours(), &[PREDATOR, GRASS]);
    assert_eq!(apart.particles().energy()[1].to_bits(), 6.0_f32.to_bits());
    assert_eq!((apart.converted(), apart.starved()), (0, 1));
}

#[test]
fn a_gain_to_a_particle_that_is_itself_converted_is_discarded() {
    // A (colour 0) converts B (colour 1) while B, by its old colour, converts C (colour 2)
    // and is credited 5 for it. B's reset discards the 5. A and C are 4 apart: no contact.
    let table = energy(&[3.0, 7.0, 11.0], &[0.0; 3], &[0, 1, 2]);
    let rules = forceless(
        table,
        vec![rule(0, 1, 0, 1.0, 1.0), rule(1, 2, 1, 1.0, 5.0)],
    );
    let mut sim = placed(rules, &[48.0, 50.0, 52.0], &[0, 1, 2]);
    let start = sim.particles().energy().to_vec();
    sim.step();

    assert_eq!(sim.particles().colours(), &[0, 0, 1]);
    let after = sim.particles().energy();
    assert_eq!(after[0].to_bits(), (start[0] + 1.0).to_bits());
    assert_eq!(after[1].to_bits(), 3.0_f32.to_bits());
    assert_eq!(after[2].to_bits(), 7.0_f32.to_bits());
    assert_eq!((sim.converted(), sim.starved()), (2, 0));
}

#[test]
fn a_predator_that_starves_in_a_step_still_converts_in_it() {
    // No gain, so eating does not save the predator: it starves into grass in the step in
    // which it turns the prey into a predator.
    let table = energy(&[1.0, 0.0, 6.0], &[100.0, 0.0, 0.0], &[2, 1, 2]);
    let rules = forceless(table, vec![rule(0, 1, 0, 1.0, 0.0)]);
    let mut sim = placed(rules, &[50.0, 52.0], &[PREDATOR, PREY]);
    sim.step();
    assert_eq!(sim.particles().colours(), &[GRASS, PREDATOR]);
    assert_eq!(
        energy_bits(sim.particles()),
        vec![6.0_f32.to_bits(), 1.0_f32.to_bits()]
    );
    assert_eq!((sim.converted(), sim.starved()), (1, 1));
}

#[test]
fn a_credit_is_held_at_the_largest_finite_value() {
    let table = energy(&[3.0, 0.0], &[1.0, 0.0], &[1, 1]);
    let rules = forceless(table, vec![rule(0, 1, 0, 1.0, f32::MAX)]);
    let mut sim = placed(rules, &[48.0, 50.0, 52.0], &[1, 0, 1]);
    sim.step();
    // Two credits of `f32::MAX` would be infinite; the drain of 1/64 is below the spacing
    // of values there and leaves it unchanged.
    assert_eq!(sim.particles().energy()[1].to_bits(), f32::MAX.to_bits());
    for _ in 0..10 {
        sim.step();
        assert!(sim.particles().energy().iter().all(|e| e.is_finite()));
    }
    assert_eq!(sim.particles().colours(), &[0, 0, 0]);
    assert_eq!(sim.starved(), 0);
}

// ----- timers -----

#[test]
fn a_timer_colour_changes_on_exactly_the_expected_step() {
    // Colour 0 starves in the first step whatever its spawn fraction (it loses 1.5625 of
    // at most 1) and becomes colour 1 with exactly 0.5. Colour 1 loses exactly 1/64 a step,
    // so it reaches exactly zero on its 32nd drain, which is step 33, and becomes colour 2.
    // Colour 2 has no drain.
    let table = energy(&[1.0, 0.5, 0.0], &[100.0, 1.0, 0.0], &[1, 2, 2]);
    let mut sim = placed(forceless(table, vec![]), &[50.0], &[0]);
    assert_eq!(sim.particles().colours(), &[0]);

    sim.step();
    assert_eq!(sim.particles().colours(), &[1]);
    assert_eq!(sim.particles().energy()[0].to_bits(), 0.5_f32.to_bits());
    assert_eq!(sim.starved(), 1);

    for step in 2..=32_u32 {
        sim.step();
        assert_eq!(sim.step_count(), u64::from(step));
        assert_eq!(sim.particles().colours(), &[1], "after step {step}");
        // (33 - step) / 64 is exact in `f32`.
        let expected = (33 - step) as f32 / 64.0;
        assert_eq!(
            sim.particles().energy()[0].to_bits(),
            expected.to_bits(),
            "after step {step}"
        );
        assert_eq!(sim.starved(), 1, "after step {step}");
    }
    assert_eq!(sim.particles().energy()[0], 1.0 / 64.0);

    sim.step();
    assert_eq!(sim.step_count(), 33);
    assert_eq!(sim.particles().colours(), &[2]);
    assert_eq!(sim.particles().energy()[0].to_bits(), 0.0_f32.to_bits());
    assert_eq!(sim.starved(), 2);

    // At zero energy with no drain it stays what it is.
    for _ in 0..100 {
        sim.step();
    }
    assert_eq!(sim.particles().colours(), &[2]);
    assert_eq!(sim.particles().energy()[0].to_bits(), 0.0_f32.to_bits());
    assert_eq!((sim.converted(), sim.starved()), (0, 2));
}

#[test]
fn a_colour_without_drain_never_starves() {
    // Colour 0 has no energy at all and colour 1 has some; neither has a drain, and their
    // `starve_to` would change the colour if it were ever used.
    let table = energy(&[0.0, 2.0], &[0.0, 0.0], &[1, 0]);
    let mut sim = placed(
        forceless(table, vec![]),
        &[10.0, 30.0, 50.0, 70.0],
        &[0, 1, 0, 1],
    );
    let start = energy_bits(sim.particles());
    assert_eq!(start[0], 0.0_f32.to_bits());
    assert_eq!(start[1], (2.0 * reference_fraction(1)).to_bits());
    for _ in 0..500 {
        sim.step();
    }
    assert_eq!(sim.particles().colours(), &[0, 1, 0, 1]);
    assert_eq!(energy_bits(sim.particles()), start);
    assert_eq!((sim.converted(), sim.starved()), (0, 0));
}

#[test]
fn starving_into_the_same_colour_refills_and_is_counted() {
    let table = energy(&[0.5], &[1.0], &[0]);
    let mut sim = placed(forceless(table, vec![]), &[20.0, 50.0, 80.0], &[0, 0, 0]);
    let start = sim.particles().energy().to_vec();

    // A spawn energy is 0.5 times a multiple of 2^-24 and every step takes exactly 1/64, so
    // the arithmetic is exact: the first refill is on step `ceil(start * 64)`, and from
    // then on a full 0.5 lasts exactly 32 steps.
    let first: Vec<u64> = start
        .iter()
        .map(|&e| (f64::from(e) * 64.0).ceil() as u64)
        .collect();
    assert!(first.iter().all(|&step| (1..=32).contains(&step)));
    assert!(
        first[0] != first[1] && first[1] != first[2] && first[0] != first[2],
        "the stagger spreads the first refills: {first:?}"
    );

    let mut refills = 0_u64;
    for step in 1..=200_u64 {
        sim.step();
        for (index, &level) in sim.particles().energy().iter().enumerate() {
            let due = step >= first[index] && (step - first[index]).is_multiple_of(32);
            assert_eq!(
                level.to_bits() == 0.5_f32.to_bits(),
                due,
                "particle {index} after step {step} has {level}"
            );
            assert!(level > 0.0 && level <= 0.5);
            refills += u64::from(due);
        }
        assert_eq!(sim.starved(), refills, "after step {step}");
    }
    assert_eq!(sim.particles().colours(), &[0, 0, 0]);
    assert!(refills >= 15, "{refills}");
    assert_eq!(sim.converted(), 0);
}

#[test]
fn a_colour_with_no_initial_energy_and_a_drain_lasts_one_step() {
    // A chain of colours with zero initial energy: one colour change per step.
    let table = energy(&[0.0, 0.0, 0.0, 9.0], &[1.0, 1.0, 1.0, 0.0], &[1, 2, 3, 3]);
    let mut sim = placed(forceless(table, vec![]), &[50.0], &[0]);
    for expected in [1, 2, 3] {
        sim.step();
        assert_eq!(sim.particles().colours(), &[expected]);
    }
    assert_eq!(sim.particles().energy()[0].to_bits(), 9.0_f32.to_bits());
    sim.step();
    assert_eq!(sim.particles().colours(), &[3]);
    assert_eq!(sim.starved(), 3);
}

// ----- the counters -----

#[test]
fn the_counters_match_the_colour_changes_of_a_run() {
    // In the food chain every colour change names its cause: prey to predator is a
    // conversion; predator to grass and grass to prey are starvations.
    let mut sim = chain_sim(41, 0.3);
    assert_eq!((sim.converted(), sim.starved()), (0, 0));
    let (mut converted, mut starved) = (0_u64, 0_u64);
    for step in 1..=600 {
        let before = sim.particles().colours().to_vec();
        sim.step();
        for (index, (&old, &new)) in before.iter().zip(sim.particles().colours()).enumerate() {
            match (old, new) {
                _ if old == new => {}
                (PREY, PREDATOR) => converted += 1,
                (PREDATOR, GRASS) | (GRASS, PREY) => starved += 1,
                _ => panic!("particle {index} went from {old} to {new} in step {step}"),
            }
        }
        assert_eq!(sim.converted(), converted, "after step {step}");
        assert_eq!(sim.starved(), starved, "after step {step}");
    }
    assert!(converted > 50, "{converted} conversions");
    assert!(starved > 200, "{starved} starvations");
}

#[test]
fn a_clone_keeps_the_counters_and_set_rules_does_not_reset_them() {
    let mut sim = chain_sim(42, 0.3);
    for _ in 0..300 {
        sim.step();
    }
    let counted = (sim.converted(), sim.starved());
    assert!(counted.0 > 0 && counted.1 > 0);
    assert_eq!((sim.clone().converted(), sim.clone().starved()), counted);
    let rules = sim.rules().clone();
    sim.set_rules(rules).unwrap();
    assert_eq!((sim.converted(), sim.starved()), counted);
}

// ----- set_rules -----

#[test]
fn set_rules_keeps_the_energies_when_both_rule_sets_have_a_table() {
    let mut sim = chain_sim(51, 0.3);
    for _ in 0..150 {
        sim.step();
    }
    let energies = energy_bits(sim.particles());
    let colours = sim.particles().colours().to_vec();
    let rules = sim.rules().clone();

    // What the app's nudges do: a new matrix, new parameters.
    let nudged = rules.with_matrix(vec![0.25; 9]).unwrap();
    assert_eq!(nudged.energy(), rules.energy());
    sim.set_rules(nudged).unwrap();
    assert_eq!(energy_bits(sim.particles()), energies);

    let params = Params {
        friction: 3.0,
        ..*rules.params()
    };
    let nudged = rules.with_params(params).unwrap();
    assert_eq!(nudged.energy(), rules.energy());
    assert_eq!(nudged.conversions(), rules.conversions());
    sim.set_rules(nudged).unwrap();
    assert_eq!(energy_bits(sim.particles()), energies);

    // Another table: the energies are still kept, not refilled from it.
    let other = energy(&[50.0, 60.0, 70.0], &[2.0, 2.0, 2.0], &[0, 1, 2]);
    sim.set_rules(rules.with_energy(Some(other)).unwrap())
        .unwrap();
    assert_eq!(energy_bits(sim.particles()), energies);
    assert_eq!(sim.particles().colours(), colours);
}

#[test]
fn set_rules_without_a_table_empties_the_energies_and_a_table_fills_them_again() {
    let mut sim = chain_sim(52, 0.3);
    for _ in 0..150 {
        sim.step();
    }
    let rules = sim.rules().clone();
    let steps = sim.step_count();

    // Removing the table: the conversions with gains go first (see `RuleSet::with_energy`).
    let plain = rules
        .with_conversions(None)
        .unwrap()
        .with_energy(None)
        .unwrap();
    sim.set_rules(plain).unwrap();
    assert!(sim.particles().energy().is_empty());
    let starved = sim.starved();
    for _ in 0..20 {
        sim.step();
    }
    assert!(sim.particles().energy().is_empty());
    assert_eq!(sim.starved(), starved);

    // Adding a table to particles without energy: filled as at the start of a run, from
    // the colours the particles have now.
    let colours = sim.particles().colours().to_vec();
    sim.set_rules(rules.clone()).unwrap();
    assert_eq!(sim.particles().colours(), colours);
    assert_eq!(
        energy_bits(sim.particles()),
        spawn_energy_bits(sim.particles(), &chain_table())
    );
    assert_eq!(sim.step_count(), steps + 20);

    // And it runs on from there.
    for _ in 0..200 {
        sim.step();
    }
    assert_eq!(sim.particles().energy().len(), 300);
    assert!(sim.starved() > starved);
}

#[test]
fn a_refused_set_rules_leaves_the_energies_in_place() {
    let mut sim = chain_sim(53, 0.3);
    for _ in 0..50 {
        sim.step();
    }
    let energies = energy_bits(sim.particles());
    let rules = sim.rules().clone();
    // Two colours cannot hold particles of colour 2.
    let two = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
    assert_eq!(sim.set_rules(two), Err(SimError::ColourOutOfRange));
    assert_eq!(sim.rules(), &rules);
    assert_eq!(energy_bits(sim.particles()), energies);
}

#[test]
fn the_with_methods_keep_the_table_and_the_gains() {
    let rules = chain_rules(7, 0.3);
    let table = chain_table();
    let matrix = rules.with_matrix(vec![-0.5; 9]).unwrap();
    let params = rules
        .with_params(Params {
            max_speed: 150.0,
            ..*rules.params()
        })
        .unwrap();
    for changed in [&matrix, &params] {
        assert_eq!(changed.energy(), Some(&table));
        assert_eq!(changed.conversions(), rules.conversions());
        assert_eq!(changed.conversions().unwrap().rules()[0].gain, 1.5);
    }
    assert_ne!(matrix.matrix(), rules.matrix());
    assert_eq!(params.params().max_speed, 150.0);
}

// ----- mean_energy -----

#[test]
fn mean_energy_averages_each_colour_and_is_zero_where_there_is_nothing() {
    let rules = forceless(chain_table(), vec![]);
    let sim = placed(
        rules,
        &[10.0, 30.0, 50.0, 70.0],
        &[PREDATOR, GRASS, PREDATOR, PREY],
    );
    let e = sim.particles().energy();
    let mean = mean_energy(sim.particles(), 3);
    assert_eq!(mean.len(), 3);
    assert_eq!(mean[0], (f64::from(e[0]) + f64::from(e[2])) / 2.0);
    assert_eq!(mean[1], 0.0);
    assert_eq!(mean[2], f64::from(e[1]));
    assert!(mean[0] > 0.0 && mean[0] <= 3.0);

    // A longer table lines up with it and has zeros for the colours without a particle; a
    // shorter one leaves the other colours out.
    let wide = mean_energy(sim.particles(), 5);
    assert_eq!(wide[..3], mean[..]);
    assert_eq!(wide[3..], [0.0, 0.0]);
    assert_eq!(mean_energy(sim.particles(), 1), vec![mean[0]]);
    assert_eq!(mean_energy(sim.particles(), 0), Vec::<f64>::new());

    // Without energy rules, and for particles outside a simulation: all zeros.
    let plain = RuleSet::new(3, vec![0.0; 9], quiet_params()).unwrap();
    let bare = placed(plain, &[10.0, 30.0], &[0, 2]);
    assert_eq!(mean_energy(bare.particles(), 3), vec![0.0; 3]);
    assert_eq!(mean_energy(&Particles::default(), 2), vec![0.0; 2]);
}

#[test]
fn mean_energy_follows_a_run() {
    let mut sim = chain_sim(61, 0.3);
    for _ in 0..300 {
        sim.step();
    }
    let particles = sim.particles();
    let mean = mean_energy(particles, 3);
    for colour in 0..3_u8 {
        let levels: Vec<f64> = particles
            .colours()
            .iter()
            .zip(particles.energy())
            .filter(|(c, _)| **c == colour)
            .map(|(_, &level)| f64::from(level))
            .collect();
        assert!(!levels.is_empty(), "colour {colour} died out");
        let expected = levels.iter().sum::<f64>() / levels.len() as f64;
        assert_eq!(mean[colour as usize], expected, "colour {colour}");
    }
    // Prey has no drain and no gain: it stays at its initial energy of zero.
    assert_eq!(mean[PREY as usize], 0.0);
    assert!(mean[GRASS as usize] > 0.0 && mean[GRASS as usize] <= 6.0);
    assert!(mean[PREDATOR as usize] > 0.0);
}

// ----- validation, through the public API -----

#[test]
fn every_energy_error_is_reported_with_its_payload() {
    assert_eq!(
        ConversionSet::new(3.0, vec![rule(0, 1, 0, 0.5, -1.0)]).err(),
        Some(SimError::InvalidGain {
            rule: 0,
            value: -1.0
        })
    );
    assert_eq!(
        EnergySet::new(vec![1.0, 1.0], vec![1.0], vec![0, 0]).err(),
        Some(SimError::InvalidEnergyLength {
            field: "drain",
            len: 1,
            expected: 2
        })
    );
    assert_eq!(
        EnergySet::new(vec![1.0, 1.0], vec![1.0, 1.0], vec![0]).err(),
        Some(SimError::InvalidEnergyLength {
            field: "starve_to",
            len: 1,
            expected: 2
        })
    );
    assert_eq!(
        EnergySet::new(vec![1.0, -2.0], vec![1.0, 1.0], vec![0, 0]).err(),
        Some(SimError::InvalidEnergyValue {
            field: "initial",
            colour: 1,
            value: -2.0
        })
    );
    assert_eq!(
        EnergySet::new(vec![1.0, 2.0], vec![f32::INFINITY, 1.0], vec![0, 0]).err(),
        Some(SimError::InvalidEnergyValue {
            field: "drain",
            colour: 0,
            value: f32::INFINITY
        })
    );

    let plain = RuleSet::new(3, vec![0.0; 9], quiet_params()).unwrap();
    assert_eq!(
        plain
            .with_energy(Some(energy(&[1.0, 1.0], &[1.0, 1.0], &[0, 0])))
            .err(),
        Some(SimError::InvalidEnergyLength {
            field: "initial",
            len: 2,
            expected: 3
        })
    );
    assert_eq!(
        plain
            .with_energy(Some(energy(&[1.0; 3], &[1.0; 3], &[0, 5, 0])))
            .err(),
        Some(SimError::StarveColourOutOfRange {
            colour: 1,
            value: 5,
            colours: 3
        })
    );
    let gaining = ConversionSet::new(3.0, vec![rule(0, 1, 0, 0.5, 1.5)]).unwrap();
    assert_eq!(
        plain.with_conversions(Some(gaining)).err(),
        Some(SimError::GainWithoutEnergy {
            rule: 0,
            value: 1.5
        })
    );
}

#[test]
fn the_energy_checks_come_in_the_stated_order() {
    // In a conversion rule: the probability, then the gain, then a duplicate pair.
    let bad_probability_and_gain = Conversion {
        probability: 2.0,
        ..rule(0, 1, 0, 0.5, -1.0)
    };
    assert_eq!(
        ConversionSet::new(3.0, vec![bad_probability_and_gain]).err(),
        Some(SimError::InvalidProbability {
            rule: 0,
            value: 2.0
        })
    );
    assert_eq!(
        ConversionSet::new(3.0, vec![rule(0, 1, 0, 0.5, 0.0), rule(0, 1, 2, 0.5, -1.0)]).err(),
        Some(SimError::InvalidGain {
            rule: 1,
            value: -1.0
        })
    );

    // In an energy set: the lengths, then the values in colour order, initial before drain.
    assert_eq!(
        EnergySet::new(vec![-1.0, 1.0], vec![1.0], vec![0]).err(),
        Some(SimError::InvalidEnergyLength {
            field: "drain",
            len: 1,
            expected: 2
        })
    );
    assert_eq!(
        EnergySet::new(vec![1.0, -3.0], vec![-2.0, -4.0], vec![0, 0]).err(),
        Some(SimError::InvalidEnergyValue {
            field: "drain",
            colour: 0,
            value: -2.0
        })
    );

    // In a rule set: the conversion checks, then the table's length, then `starve_to`.
    let plain = RuleSet::new(3, vec![0.0; 9], quiet_params()).unwrap();
    assert_eq!(
        plain
            .with_energy(Some(energy(&[1.0, 1.0], &[1.0, 1.0], &[9, 9])))
            .err(),
        Some(SimError::InvalidEnergyLength {
            field: "initial",
            len: 2,
            expected: 3
        })
    );
    let out_of_range = ConversionSet::new(3.0, vec![rule(0, 7, 0, 0.5, 1.5)]).unwrap();
    assert_eq!(
        plain.with_conversions(Some(out_of_range)).err(),
        Some(SimError::ConversionColourOutOfRange {
            rule: 0,
            field: "from",
            value: 7,
            colours: 3
        })
    );

    // The parts go in and out in order: energy before gains, gains out before energy.
    let rules = chain_rules(1, 0.3);
    assert_eq!(
        rules.with_energy(None).err(),
        Some(SimError::GainWithoutEnergy {
            rule: 0,
            value: 1.5
        })
    );
    let emptied = rules.with_conversions(None).unwrap();
    assert!(emptied.energy().is_some());
    assert!(emptied.with_energy(None).unwrap().energy().is_none());
}
