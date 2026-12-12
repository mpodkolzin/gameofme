//! Integration tests through the public API only: determinism, extreme parameters,
//! coincident particles, and the neighbour-search seam.
//!
//! Determinism tests compare two runs with each other instead of hard-coding floats, because
//! the one `exp` call per step is only guaranteed identical on the same build and machine.

use std::cell::Cell;
use std::rc::Rc;

use gameofme_sim::{
    AllPairs, NeighbourSearch, Params, Particles, Rng, RuleSet, Simulation, SpatialGrid, Vec2,
    World,
};

const DT: f32 = 1.0 / 60.0;

/// The standard run: 300 particles, 6 colours, random rules, default parameters.
fn build(seed: u64) -> Simulation {
    let world = World::new(500.0, 400.0).unwrap();
    let mut rng = Rng::new(seed);
    let particles = Particles::spawn_uniform(&world, 300, 6, &mut rng).unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
    Simulation::new(world, rules, particles, DT).unwrap()
}

/// Every float of the state as raw bits, so `-0.0` and `0.0` (and any NaN) compare as
/// different rather than as equal or unequal by float rules.
fn bits<N: NeighbourSearch>(sim: &Simulation<N>) -> Vec<u32> {
    let p = sim.particles();
    p.positions()
        .iter()
        .chain(p.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .collect()
}

fn assert_same_state<A: NeighbourSearch, B: NeighbourSearch>(a: &Simulation<A>, b: &Simulation<B>) {
    assert_eq!(a.step_count(), b.step_count());
    assert_eq!(a.particles().colours(), b.particles().colours());
    assert_eq!(bits(a), bits(b), "state differs at step {}", a.step_count());
}

/// Asserts the invariants the design promises after any step with any valid input.
fn assert_healthy<N: NeighbourSearch>(sim: &Simulation<N>, label: &str) {
    let (w, h) = (sim.world().width(), sim.world().height());
    let cap = sim.rules().params().max_speed as f64 * (1.0 + 1e-6);
    let step = sim.step_count();
    let p = sim.particles();
    for (i, pos) in p.positions().iter().enumerate() {
        assert!(
            pos.is_finite(),
            "{label}: step {step}, position {i} = {pos:?}"
        );
        assert!(
            pos.x >= 0.0 && pos.x < w && pos.y >= 0.0 && pos.y < h,
            "{label}: step {step}, position {i} = {pos:?} is outside the world"
        );
    }
    for (i, v) in p.velocities().iter().enumerate() {
        assert!(v.is_finite(), "{label}: step {step}, velocity {i} = {v:?}");
        let speed = (v.x as f64).hypot(v.y as f64);
        assert!(
            speed <= cap,
            "{label}: step {step}, speed {i} = {speed} exceeds {cap}"
        );
    }
}

// --- identical state for the same seed, rules and step count ---

#[test]
fn same_seed_same_state() {
    let mut a = build(20_261_209);
    let mut b = build(20_261_209);
    assert_same_state(&a, &b);
    let initial = bits(&a);
    for _ in 0..200 {
        a.step();
        b.step();
    }
    assert_eq!(a.step_count(), 200);
    assert_same_state(&a, &b);
    assert_eq!(a.particles(), b.particles());
    // Equal because both ran, not because both stood still.
    assert_ne!(bits(&a), initial);
    assert!(a.particles().velocities().iter().any(|v| *v != Vec2::ZERO));
}

#[test]
fn different_seed_different_state() {
    let mut a = build(1);
    let mut b = build(2);
    assert_eq!(a.particles().len(), b.particles().len());
    let (start_a, start_b) = (bits(&a), bits(&b));
    assert_ne!(start_a, start_b);
    for _ in 0..200 {
        a.step();
        b.step();
    }
    assert_ne!(bits(&a), bits(&b));
    // Each run actually moved, so `same_seed_same_state` is not comparing two frozen worlds.
    assert_ne!(bits(&a), start_a);
    assert_ne!(bits(&b), start_b);
    let moved = a
        .particles()
        .velocities()
        .iter()
        .filter(|v| **v != Vec2::ZERO)
        .count();
    assert!(moved > 250, "only {moved} of 300 particles are moving");
}

#[test]
fn clone_then_step_matches() {
    let mut original = build(77);
    for _ in 0..60 {
        original.step();
    }
    let mut copy = original.clone();
    assert_same_state(&original, &copy);
    for _ in 0..60 {
        original.step();
        copy.step();
        assert_same_state(&original, &copy);
    }
    assert_eq!(copy.step_count(), 120);
}

#[test]
fn stepping_in_two_halves_matches_one_run() {
    let mut whole = build(5);
    for _ in 0..100 {
        whole.step();
    }
    // Rebuild from the half-way state through the public constructors only.
    let mut half = build(5);
    for _ in 0..50 {
        half.step();
    }
    let p = half.particles();
    let particles = Particles::new(
        p.positions().to_vec(),
        p.velocities().to_vec(),
        p.colours().to_vec(),
    )
    .unwrap();
    let mut resumed = Simulation::new(*half.world(), half.rules().clone(), particles, DT).unwrap();
    for _ in 0..50 {
        resumed.step();
    }
    assert_eq!(bits(&whole), bits(&resumed));
}

#[test]
fn same_seed_gives_the_same_rules_and_spawn() {
    let world = World::new(500.0, 400.0).unwrap();
    let make = |seed: u64| {
        let mut rng = Rng::new(seed);
        let particles = Particles::spawn_uniform(&world, 300, 6, &mut rng).unwrap();
        let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
        (particles, rules)
    };
    assert_eq!(make(9), make(9));
    assert_ne!(make(9), make(10));
}

// --- no NaN with extreme parameters ---

struct Extreme {
    label: &'static str,
    world: f32,
    params: Params,
    dt: f32,
}

fn extreme_cases() -> Vec<Extreme> {
    let base = Params::default();
    let case = |label, world, params, dt| Extreme {
        label,
        world,
        params,
        dt,
    };
    vec![
        case(
            "force_strength = f32::MAX",
            500.0,
            Params {
                force_strength: f32::MAX,
                ..base
            },
            DT,
        ),
        case("dt = 1e30", 500.0, base, 1e30),
        case(
            "max_speed = f32::MAX with dt = 1e30",
            500.0,
            Params {
                max_speed: f32::MAX,
                ..base
            },
            1e30,
        ),
        case(
            "friction = 0",
            500.0,
            Params {
                friction: 0.0,
                ..base
            },
            DT,
        ),
        case(
            "friction = f32::MAX",
            500.0,
            Params {
                friction: f32::MAX,
                ..base
            },
            DT,
        ),
        case(
            "all radii 0",
            500.0,
            Params {
                r_repel: 0.0,
                r_peak: 0.0,
                r_attract: 0.0,
                ..base
            },
            DT,
        ),
        case(
            "r_attract = f32::MAX",
            500.0,
            Params {
                r_attract: f32::MAX,
                ..base
            },
            DT,
        ),
        case("1e-3 world", 1e-3, base, DT),
        case("1e30 world", 1e30, base, DT),
        // Combinations beyond the design's list, where two overflows meet.
        case(
            "everything f32::MAX, frictionless, dt = 1e30",
            500.0,
            Params {
                r_repel: f32::MAX,
                r_peak: f32::MAX,
                r_attract: f32::MAX,
                force_strength: f32::MAX,
                friction: 0.0,
                max_speed: f32::MAX,
            },
            1e30,
        ),
        case(
            "1e30 world, frictionless, max_speed = f32::MAX, dt = 1e30",
            1e30,
            Params {
                r_attract: f32::MAX,
                force_strength: f32::MAX,
                friction: 0.0,
                max_speed: f32::MAX,
                ..base
            },
            1e30,
        ),
        case(
            "max_speed = 0",
            500.0,
            Params {
                max_speed: 0.0,
                ..base
            },
            DT,
        ),
        case("dt = f32::MIN_POSITIVE", 500.0, base, f32::MIN_POSITIVE),
    ]
}

#[test]
fn extreme_parameters_stay_finite() {
    for case in extreme_cases() {
        let world = World::new(case.world, case.world).unwrap();
        let mut rng = Rng::new(404);
        let particles = Particles::spawn_uniform(&world, 50, 6, &mut rng).unwrap();
        let rules = RuleSet::random(6, case.params, &mut rng).unwrap();
        let mut sim = Simulation::new(world, rules, particles, case.dt).unwrap();
        assert_healthy(&sim, case.label);
        for _ in 0..100 {
            sim.step();
            assert_healthy(&sim, case.label);
        }
        assert_eq!(sim.step_count(), 100);
    }
}

#[test]
fn coincident_particles_stay_finite() {
    let world = World::new(500.0, 400.0).unwrap();
    let mut rng = Rng::new(12);
    let point = Vec2::new(123.0, 45.0);
    let colours: Vec<u8> = (0..50).map(|_| rng.next_below(6) as u8).collect();
    let particles = Particles::new(vec![point; 50], vec![Vec2::ZERO; 50], colours).unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
    let mut sim = Simulation::new(world, rules, particles, DT).unwrap();
    for _ in 0..100 {
        sim.step();
        assert_healthy(&sim, "coincident");
    }
    // A pair at distance zero exerts no force, so nothing ever moves.
    assert!(sim.particles().positions().iter().all(|p| *p == point));
    assert!(
        sim.particles()
            .velocities()
            .iter()
            .all(|v| *v == Vec2::ZERO)
    );
}

#[test]
fn coincident_particles_with_a_distant_neighbour_stay_finite() {
    // The coincident pair ignores itself but still feels the third particle.
    let world = World::new(500.0, 400.0).unwrap();
    let positions = vec![
        Vec2::new(100.0, 100.0),
        Vec2::new(100.0, 100.0),
        Vec2::new(140.0, 100.0),
    ];
    let particles = Particles::new(positions, vec![Vec2::ZERO; 3], vec![0, 0, 0]).unwrap();
    let rules = RuleSet::new(1, vec![1.0], Params::default()).unwrap();
    let mut sim = Simulation::new(world, rules, particles, DT).unwrap();
    for _ in 0..100 {
        sim.step();
        assert_healthy(&sim, "coincident plus one");
    }
    let p = sim.particles();
    assert_eq!(p.positions()[0], p.positions()[1]);
    assert_eq!(p.velocities()[0], p.velocities()[1]);
    assert!(p.positions()[0].x > 100.0, "the pair was not attracted");
}

#[test]
fn isolated_particle_with_overflowing_strength_times_dt() {
    // strength * dt overflows to infinity; multiplied by a zero force sum that would be NaN.
    let world = World::new(500.0, 400.0).unwrap();
    let params = Params {
        force_strength: f32::MAX,
        ..Params::default()
    };
    let start = Vec2::new(250.0, 200.0);
    let rules = RuleSet::new(1, vec![1.0], params).unwrap();

    let resting = Particles::new(vec![start], vec![Vec2::ZERO], vec![0]).unwrap();
    let mut sim = Simulation::new(world, rules.clone(), resting, 1e30).unwrap();
    for _ in 0..10 {
        sim.step();
        assert_healthy(&sim, "isolated at rest");
    }
    assert_eq!(sim.particles().positions(), &[start]);
    assert_eq!(sim.particles().velocities(), &[Vec2::ZERO]);

    let moving = Particles::new(vec![start], vec![Vec2::new(50.0, -20.0)], vec![0]).unwrap();
    let mut sim = Simulation::new(world, rules, moving, 1e30).unwrap();
    for _ in 0..10 {
        sim.step();
        assert_healthy(&sim, "isolated and moving");
    }
}

// --- the seam for the spatial hash ---

/// A test-only search that wraps `AllPairs` and passes on only the candidates that are truly
/// within the radius, plus every third index no matter how far away it is. It is a legal
/// implementation of the contract: all near neighbours, some extra far ones, ascending.
#[derive(Debug, Clone, Default)]
struct NearPlusExtras {
    inner: AllPairs,
    world: Option<World>,
    positions: Vec<Vec2>,
    radius: f32,
    near: Rc<Cell<u64>>,
    extra: Rc<Cell<u64>>,
    skipped: Rc<Cell<u64>>,
}

impl NeighbourSearch for NearPlusExtras {
    fn prepare(&mut self, world: &World, positions: &[Vec2], radius: f32) {
        self.inner.prepare(world, positions, radius);
        self.world = Some(*world);
        self.positions.clear();
        self.positions.extend_from_slice(positions);
        self.radius = radius;
    }

    fn for_each_candidate<F: FnMut(usize)>(&self, i: usize, mut visit: F) {
        let world = self.world.expect("prepare is called before any query");
        self.inner.for_each_candidate(i, |j| {
            let dv = world.delta(self.positions[i], self.positions[j]);
            // The same f64 distance the step uses, so "near" means the same thing in both.
            let (dx, dy) = (dv.x as f64, dv.y as f64);
            let d = (dx * dx + dy * dy).sqrt() as f32;
            if d < self.radius {
                self.near.set(self.near.get() + 1);
                visit(j);
            } else if j % 3 == 0 {
                self.extra.set(self.extra.get() + 1);
                visit(j);
            } else {
                self.skipped.set(self.skipped.get() + 1);
            }
        });
    }
}

#[test]
fn reversed_order_search_differs_or_contract_test() {
    let world = World::new(500.0, 400.0).unwrap();
    let mut rng = Rng::new(31_337);
    let particles = Particles::spawn_uniform(&world, 300, 6, &mut rng).unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();

    let search = NearPlusExtras::default();
    let (near, extra, skipped) = (
        search.near.clone(),
        search.extra.clone(),
        search.skipped.clone(),
    );
    let mut reference = Simulation::with_search(
        world,
        rules.clone(),
        particles.clone(),
        DT,
        AllPairs::default(),
    )
    .unwrap();
    let mut padded = Simulation::with_search(world, rules, particles, DT, search).unwrap();

    for _ in 0..100 {
        reference.step();
        padded.step();
        assert_same_state(&reference, &padded);
    }
    assert_eq!(padded.step_count(), 100);

    // The test only means something if the search really did all three things.
    assert!(near.get() > 0, "no near candidates were visited");
    assert!(extra.get() > 0, "no far-away extras were visited");
    assert!(skipped.get() > 0, "nothing was left out");
    assert!(
        reference
            .particles()
            .velocities()
            .iter()
            .any(|v| *v != Vec2::ZERO)
    );
}

#[test]
fn search_that_also_offers_the_particle_itself_matches_all_pairs() {
    /// Visits every index including `i`. The step must skip `j == i` on its own.
    #[derive(Debug, Clone, Default)]
    struct Everyone {
        len: usize,
    }
    impl NeighbourSearch for Everyone {
        fn prepare(&mut self, _world: &World, positions: &[Vec2], _radius: f32) {
            self.len = positions.len();
        }
        fn for_each_candidate<F: FnMut(usize)>(&self, _i: usize, visit: F) {
            (0..self.len).for_each(visit);
        }
    }

    let world = World::new(500.0, 400.0).unwrap();
    let mut rng = Rng::new(8);
    let particles = Particles::spawn_uniform(&world, 100, 6, &mut rng).unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
    let mut reference = Simulation::with_search(
        world,
        rules.clone(),
        particles.clone(),
        DT,
        AllPairs::default(),
    )
    .unwrap();
    let mut everyone =
        Simulation::with_search(world, rules, particles, DT, Everyone::default()).unwrap();
    for _ in 0..50 {
        reference.step();
        everyone.step();
    }
    assert_same_state(&reference, &everyone);
}

// --- a radius changed through `set_rules` reaches the search ---

/// The same matrix with a different interaction radius, the inner radii scaled to match.
fn with_radius(rules: &RuleSet, radius: f32) -> RuleSet {
    let params = Params {
        r_repel: radius / 3.0,
        r_peak: radius / 3.0 * 2.0,
        r_attract: radius,
        ..*rules.params()
    };
    RuleSet::new(rules.colours(), rules.matrix().to_vec(), params).unwrap()
}

#[test]
fn set_rules_radius_reaches_prepare() {
    /// All-pairs, but it records the radius and counts the calls `prepare` receives.
    #[derive(Debug, Clone, Default)]
    struct RecordsRadius {
        inner: AllPairs,
        radius: Rc<Cell<f32>>,
        calls: Rc<Cell<u32>>,
    }
    impl NeighbourSearch for RecordsRadius {
        fn prepare(&mut self, world: &World, positions: &[Vec2], radius: f32) {
            self.inner.prepare(world, positions, radius);
            self.radius.set(radius);
            self.calls.set(self.calls.get() + 1);
        }
        fn for_each_candidate<F: FnMut(usize)>(&self, i: usize, visit: F) {
            self.inner.for_each_candidate(i, visit);
        }
    }

    let world = World::new(500.0, 400.0).unwrap();
    let mut rng = Rng::new(3);
    let particles = Particles::spawn_uniform(&world, 20, 6, &mut rng).unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
    assert_eq!(rules.params().r_attract, 75.0);

    let search = RecordsRadius {
        // Not a radius any rule set here uses, so a recorded 75 can only come from `prepare`.
        radius: Rc::new(Cell::new(-1.0)),
        ..RecordsRadius::default()
    };
    let (seen, calls) = (search.radius.clone(), search.calls.clone());
    let mut sim = Simulation::with_search(world, rules.clone(), particles, DT, search).unwrap();
    assert_eq!((seen.get(), calls.get()), (-1.0, 0));

    sim.step();
    assert_eq!((seen.get(), calls.get()), (75.0, 1));

    sim.set_rules(with_radius(&rules, 30.0)).unwrap();
    // The new radius arrives with the next step, not before.
    assert_eq!((seen.get(), calls.get()), (75.0, 1));
    sim.step();
    assert_eq!((seen.get(), calls.get()), (30.0, 2));
    sim.step();
    assert_eq!((seen.get(), calls.get()), (30.0, 3));
}

#[test]
fn grid_follows_radius_changes_mid_run() {
    let world = World::new(500.0, 400.0).unwrap();
    let mut rng = Rng::new(2_612);
    let particles = Particles::spawn_uniform(&world, 300, 6, &mut rng).unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
    // `Simulation::new` is the grid; the annotations fail to compile if that changes.
    let mut grid: Simulation<SpatialGrid> =
        Simulation::new(world, rules.clone(), particles.clone(), DT).unwrap();
    let mut oracle: Simulation<AllPairs> =
        Simulation::with_search(world, rules.clone(), particles, DT, AllPairs::default()).unwrap();

    // Grid, finer grid, fallback, finest grid with nothing interacting, and back. The layouts
    // are what a `SpatialGrid` takes for 300 particles in this world at each radius; 20 and 0
    // are both limited by the budget of one cell per particle.
    let stages: [(f32, (usize, usize)); 5] = [
        (75.0, (6, 5)),
        (20.0, (19, 15)),
        (400.0, (1, 1)),
        (0.0, (19, 15)),
        (75.0, (6, 5)),
    ];
    for (stage, (radius, cells)) in stages.into_iter().enumerate() {
        let next = with_radius(&rules, radius);
        grid.set_rules(next.clone()).unwrap();
        oracle.set_rules(next).unwrap();

        let mut probe = SpatialGrid::new();
        probe.prepare(&world, grid.particles().positions(), radius);
        assert_eq!(probe.cells(), cells, "stage {stage}, radius {radius}");

        let before = bits(&grid);
        for _ in 0..40 {
            grid.step();
            oracle.step();
            assert_same_state(&grid, &oracle);
        }
        // Every stage moves the particles, so no stage compares two frozen worlds. With a
        // radius of 0 they coast on the velocity they already have.
        assert_ne!(bits(&grid), before, "stage {stage} changed nothing");
    }
    assert_eq!(grid.step_count(), 200);
    assert!(
        grid.particles()
            .velocities()
            .iter()
            .any(|v| *v != Vec2::ZERO)
    );
}
