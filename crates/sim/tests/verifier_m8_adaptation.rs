//! Verifier, milestone 8: the grid, the slow search and a controller written a second time here
//! agree through runs in which `set_rules` keeps changing the matrix, the conversions, the
//! energy and every field of the adaptation, or removes and adds it.

use gameofme_sim::{
    Adaptation, AdaptationStatus, AllPairs, Conversion, ConversionSet, EnergySet, MetricsConfig,
    NeighbourSearch, Params, Particles, Rng, RuleSet, Simulation, World, measure,
};

const DT: f32 = 1.0 / 60.0;

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * rng.next_f32()
}

fn pick<T: Copy>(rng: &mut Rng, from: &[T]) -> T {
    from[rng.next_below(from.len() as u32) as usize]
}

/// Random weights; two times in three with a conversion ring, and half of those with energy.
fn random_rules(rng: &mut Rng, colours: usize) -> RuleSet {
    let rules = RuleSet::random(colours, Params::default(), rng).unwrap();
    if rng.next_below(3) == 0 {
        return rules;
    }
    let next = |colour: usize| (colour + 1) % colours;
    let energy = rng.next_below(2) == 0;
    let rules = if energy {
        let table = EnergySet::new(
            (0..colours).map(|_| between(rng, 0.5, 4.0)).collect(),
            (0..colours).map(|_| between(rng, 0.1, 1.5)).collect(),
            (0..colours).map(next).collect(),
        );
        rules.with_energy(Some(table.unwrap())).unwrap()
    } else {
        rules
    };
    let ring = (0..colours)
        .map(|colour| Conversion {
            by: colour,
            from: next(colour),
            to: colour,
            probability: between(rng, 0.01, 0.6),
            gain: if energy { 0.5 } else { 0.0 },
        })
        .collect();
    let set = ConversionSet::new(between(rng, 15.0, 60.0), ring).unwrap();
    rules.with_conversions(Some(set)).unwrap()
}

fn random_adaptation(rng: &mut Rng) -> Adaptation {
    const GAINS: [f32; 5] = [0.0, 0.15, 1.0, 20.0, 1e6];
    let low = between(rng, 0.0, 0.8);
    Adaptation {
        low,
        high: between(rng, low + 0.02, 1.0),
        every: pick(rng, &[1, 2, 5, 7, 20, 63]),
        integral_gain: pick(rng, &GAINS),
        proportional_gain: pick(rng, &GAINS),
        bias_limit: pick(rng, &[0.0, 0.05, 0.3, 1.0, 2.0]),
    }
}

fn bits(particles: &Particles) -> Vec<u32> {
    let vectors = particles.positions().iter().chain(particles.velocities());
    vectors
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .chain(particles.energy().iter().map(|e| e.to_bits()))
        .chain(particles.colours().iter().map(|&c| u32::from(c)))
        .collect()
}

/// The controller of design 08, sections 3 and 4, kept outside the simulation.
#[derive(Default)]
struct Model {
    integral: f64,
    bias: f32,
    reading: Option<f64>,
}

impl Model {
    fn read(&mut self, adaptation: &Adaptation, reading: f64) {
        let limit = f64::from(adaptation.bias_limit);
        let error = (f64::from(adaptation.low) + f64::from(adaptation.high)) / 2.0 - reading;
        let period = f64::from(adaptation.every) * f64::from(DT);
        let gain = f64::from(adaptation.integral_gain);
        self.integral = (self.integral + gain * period * error).clamp(-limit, limit);
        let push = f64::from(adaptation.proportional_gain) * error;
        self.bias = (self.integral + push).clamp(-limit, limit) as f32;
        self.reading = Some(reading);
    }

    fn assert_is<N: NeighbourSearch>(&self, sim: &Simulation<N>, rules: &RuleSet, context: &str) {
        assert_eq!(sim.rules(), rules, "{context}");
        let adapting = rules.adaptation().is_some();
        let status = adapting.then_some(AdaptationStatus {
            reading: self.reading,
            bias: self.bias,
        });
        assert_eq!(sim.adaptation(), status, "{context}");
        let bias = if adapting { self.bias } else { 0.0 };
        let weight = |w: &f32| (w + bias).clamp(-1.0, 1.0);
        let weights: Vec<f32> = rules.matrix().iter().map(weight).collect();
        assert_eq!(sim.matrix_in_force(), weights, "{context}");
    }
}

#[test]
fn both_searches_and_an_outside_controller_agree_while_the_rules_keep_changing() {
    const STEPS: u64 = 400;
    let (mut swaps, mut readings, mut conversions) = (0, 0, 0);
    for seed in 1..=12 {
        let mut rng = Rng::new(seed ^ 0x5eed);
        let colours = 2 + rng.next_below(4) as usize;
        let world = World::new(500.0, 300.0).unwrap();
        let mut rules = random_rules(&mut rng, colours)
            .with_adaptation(Some(random_adaptation(&mut rng)))
            .unwrap();
        let mut grid: Simulation =
            Simulation::from_seed(world, rules.clone(), 150, DT, seed).unwrap();
        let spawn = Particles::spawn_uniform(&world, 150, colours, &mut Rng::new(seed)).unwrap();
        let mut slow =
            Simulation::with_search(world, rules.clone(), spawn, DT, AllPairs::default())
                .unwrap()
                .with_chance_seed(seed);
        let mut model = Model::default();
        for step in 1..=STEPS {
            let context = format!("seed {seed}, step {step}");
            if rng.next_below(40) == 0 {
                swaps += 1;
                let was_adapting = rules.adaptation().is_some();
                let adaptation = match rng.next_below(6) {
                    0 => None,
                    1 => rules.adaptation().copied(),
                    _ => Some(random_adaptation(&mut rng)),
                };
                rules = random_rules(&mut rng, colours)
                    .with_adaptation(adaptation)
                    .unwrap();
                grid.set_rules(rules.clone()).unwrap();
                slow.set_rules(rules.clone()).unwrap();
                match adaptation {
                    Some(new) if was_adapting => {
                        let limit = new.bias_limit;
                        model.integral = model.integral.clamp(-f64::from(limit), limit.into());
                        model.bias = model.bias.clamp(-limit, limit);
                    }
                    _ => model = Model::default(),
                }
                model.assert_is(&grid, &rules, &context);
            }
            grid.step();
            slow.step();
            if let Some(adaptation) = rules.adaptation()
                && step % u64::from(adaptation.every) == 0
            {
                let config = MetricsConfig::for_params(rules.params());
                model.read(adaptation, measure(&slow, &config).clustered_fraction);
                readings += 1;
            }
            model.assert_is(&grid, &rules, &context);
            model.assert_is(&slow, &rules, &context);
            if step % 20 == 0 {
                assert_eq!(bits(grid.particles()), bits(slow.particles()), "{context}");
            }
        }
        conversions += grid.converted();
    }
    assert!(swaps > 50 && readings > 300 && conversions > 100);
}
