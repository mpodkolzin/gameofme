//! Tests added by the verifier of milestone 1. Public API only.
//!
//! The first group passes on the code as verified. Each one closes a gap that mutation testing
//! found: the named change to the step or the force left every existing test green.
//!
//! The second group records the verifier's findings at extreme but valid inputs. They failed
//! on the code as first verified and were `#[ignore]`d; the amendments in section 7 of the
//! design fixed the two distance cases and turned the subnormal `max_speed` case into a
//! constructor rejection, so all of them now run.

use gameofme_sim::{Params, Particles, Rng, RuleSet, SimError, Simulation, Vec2, World, force};

const DT: f32 = 1.0 / 60.0;

fn one_colour(weight: f32, params: Params) -> RuleSet {
    RuleSet::new(1, vec![weight], params).unwrap()
}

fn speed(v: Vec2) -> f64 {
    ((v.x as f64).powi(2) + (v.y as f64).powi(2)).sqrt()
}

// --- gaps found by mutation testing; these pass ---

/// Design 1.3 step 4: the force is added first and the sum is damped. Applying friction to
/// the old velocity only (`v * damp + F * dt`) passed every existing test, because no test
/// had a force and friction together.
#[test]
fn friction_damps_the_velocity_gained_in_the_same_step() {
    let params = Params {
        r_repel: 0.0,
        r_peak: 2.0,
        r_attract: 10.0,
        friction: 2.0,
        ..Params::default()
    };
    let world = World::new(100.0, 100.0).unwrap();
    let particles = Particles::new(
        vec![Vec2::new(40.0, 50.0), Vec2::new(42.0, 50.0)],
        vec![Vec2::ZERO; 2],
        vec![0, 0],
    )
    .unwrap();
    let mut sim = Simulation::new(world, one_colour(1.0, params), particles, DT).unwrap();
    sim.step();
    let expected = (100.0 * DT) * (-(2.0 * DT)).exp();
    let v = sim.particles().velocities();
    assert!(
        (v[0].x - expected).abs() <= expected * 1e-6,
        "{} vs {expected}",
        v[0].x
    );
    assert!(
        (v[1].x + expected).abs() <= expected * 1e-6,
        "{} vs {expected}",
        v[1].x
    );
}

/// Design 1.3 step 4: damp, then limit. Limiting first and damping afterwards passed every
/// existing test, because the only speed-cap test in a simulation had zero friction.
#[test]
fn speed_cap_is_applied_after_damping() {
    let world = World::new(100.0, 100.0).unwrap();
    let particles =
        Particles::new(vec![Vec2::ZERO], vec![Vec2::new(3000.0, 4000.0)], vec![0]).unwrap();
    // Default friction 2.0: 5000 * exp(-2/60) is still far above the cap of 200.
    let mut sim =
        Simulation::new(world, one_colour(0.0, Params::default()), particles, DT).unwrap();
    sim.step();
    let s = speed(sim.particles().velocities()[0]);
    assert!((s - 200.0).abs() < 1e-3, "speed after one step is {s}");
}

/// A displacement longer than the world must be reduced by the height on the y axis. Using
/// the width for both axes passed every existing test: every simulation test that teleports
/// uses a square world.
#[test]
fn long_displacement_wraps_by_height_on_the_y_axis() {
    let world = World::new(64.0, 24.0).unwrap();
    let params = Params {
        friction: 0.0,
        max_speed: 1000.0,
        ..Params::default()
    };
    let particles = Particles::new(
        vec![Vec2::new(1.0, 2.0)],
        vec![Vec2::new(200.0, 100.0)],
        vec![0],
    )
    .unwrap();
    let mut sim = Simulation::new(world, one_colour(0.0, params), particles, 1.0).unwrap();
    sim.step();
    // x: (1 + 200) mod 64 = 9. y: (2 + 100) mod 24 = 6.
    assert_eq!(sim.particles().positions(), &[Vec2::new(9.0, 6.0)]);
}

/// Design 1.3 step 4: the displacement is reduced modulo the world before it is added to the
/// position. Dropping the `%` passed every existing test.
#[test]
fn displacement_is_reduced_before_it_is_added_to_the_position() {
    // Precision: 0.5 + 1e9 would round the 0.5 away.
    let world = World::new(100.0, 100.0).unwrap();
    let params = Params {
        friction: 0.0,
        max_speed: 1e10,
        ..Params::default()
    };
    let particles = Particles::new(
        vec![Vec2::new(0.5, 0.5)],
        vec![Vec2::new(1e9, 0.0)],
        vec![0],
    )
    .unwrap();
    let mut sim = Simulation::new(world, one_colour(0.0, params), particles, 1.0).unwrap();
    sim.step();
    assert_eq!(sim.particles().positions(), &[Vec2::new(0.5, 0.5)]);

    // Overflow: in the largest world, position + f32::MAX is infinite, and wrapping that is NaN.
    let size = f32::MAX / 4.0;
    let world = World::new(size, size).unwrap();
    let params = Params {
        friction: 0.0,
        max_speed: f32::MAX,
        ..Params::default()
    };
    let particles = Particles::new(
        vec![Vec2::new(size * 0.999, size * 0.999)],
        vec![Vec2::new(f32::MAX, f32::MAX * 0.5)],
        vec![0],
    )
    .unwrap();
    let mut sim = Simulation::new(world, one_colour(0.0, params), particles, 1.0).unwrap();
    for _ in 0..10 {
        sim.step();
        let p = sim.particles().positions()[0];
        assert!(p.is_finite(), "{p:?}");
        assert!(
            p.x >= 0.0 && p.x < size && p.y >= 0.0 && p.y < size,
            "{p:?}"
        );
    }
}

/// Design 1.3 calls the parenthesisation of `force` load-bearing: `weight * (a / a)` is
/// exactly the weight, `(weight * a) / a` is not always. The existing boundary tests use
/// weights of +-0.5 and radii 25/50/75, for which both forms are exact, so rewriting either
/// segment as `(weight * a) / b` passed every existing test.
#[test]
fn force_parenthesisation_is_pinned_for_awkward_values() {
    let mut rng = Rng::new(2026);
    let mut falling_would_differ = 0;
    let mut rising_would_differ = 0;
    for _ in 0..20_000 {
        let mut r = [
            rng.next_f32() * 100.0,
            rng.next_f32() * 100.0,
            rng.next_f32() * 100.0,
        ];
        r.sort_by(f32::total_cmp);
        let [r_repel, r_peak, r_attract] = r;
        if !(r_repel < r_peak && r_peak < r_attract) {
            continue;
        }
        let p = Params {
            r_repel,
            r_peak,
            r_attract,
            ..Params::default()
        };
        let w = rng.next_f32() * 2.0 - 1.0;

        // At r_peak the falling segment must give the weight exactly.
        assert_eq!(force(r_peak, w, &p), w, "radii {r:?}, weight {w}");
        let a = r_attract - r_peak;
        if (w * a) / a != w {
            falling_would_differ += 1;
        }

        // On the rising segment the result is weight * (ratio), bit for bit.
        let d = r_repel + (r_peak - r_repel) * rng.next_f32();
        if d >= r_repel && d < r_peak {
            let ratio = (d - r_repel) / (r_peak - r_repel);
            assert_eq!(force(d, w, &p).to_bits(), (w * ratio).to_bits());
            if (w * (d - r_repel)) / (r_peak - r_repel) != w * ratio {
                rising_would_differ += 1;
            }
        }
    }
    // The samples must include cases where the other parenthesisation gives another value.
    assert!(falling_would_differ > 0);
    assert!(rising_would_differ > 0);
}

/// The design says `delta` is exactly antisymmetric. The existing test draws random pairs,
/// which never land exactly half a world apart, so changing `d < -(w * 0.5)` to `<=` (which
/// makes both directions return `+w/2`) passed every existing test.
#[test]
fn delta_is_antisymmetric_at_exactly_half_the_world() {
    let world = World::new(100.0, 60.0).unwrap();
    let a = Vec2::new(10.0, 5.0);
    let b = Vec2::new(60.0, 35.0);
    assert_eq!(world.delta(a, b), Vec2::new(50.0, 30.0));
    assert_eq!(world.delta(b, a), Vec2::new(-50.0, -30.0));
}

// --- findings; these failed on the code as first verified ---

/// Design section 7, amendment 2: a subnormal `max_speed` is rejected. The cap cannot be
/// honoured for one, because the scaled components round up to the smallest subnormal on both
/// axes and the speed comes out at `max_speed * sqrt(2)`, 41% over. (Before the amendment
/// this test built such a simulation and asserted the cap, and failed.)
#[test]
fn subnormal_max_speed_is_rejected() {
    let max_speed = f32::from_bits(1); // 1.4e-45, the smallest positive f32
    let params = Params {
        friction: 0.0,
        max_speed,
        ..Params::default()
    };
    let expected = SimError::InvalidParam {
        field: "max_speed",
        value: max_speed,
    };
    assert_eq!(params.validate(), Err(expected.clone()));
    assert_eq!(RuleSet::new(1, vec![0.0], params), Err(expected));
}

/// Two particles 1.4e20 apart with `r_repel` = 1e24 are deep inside the repulsion radius, and
/// `force` returns about -1 for that distance. Before amendment 1, `dx * dx + dy * dy`
/// overflowed to infinity in `f32`, the pair was treated as out of range, and neither moved.
#[test]
fn pair_interacts_when_the_squared_distance_overflows() {
    let params = Params {
        r_repel: 1e24,
        r_peak: 5e24,
        r_attract: 1e25,
        friction: 0.0,
        ..Params::default()
    };
    assert!(force(1.4e20, 1.0, &params) < -0.99);
    let world = World::new(1e30, 1e30).unwrap();
    let particles = Particles::new(
        vec![Vec2::new(0.0, 0.0), Vec2::new(1e20, 1e20)],
        vec![Vec2::ZERO; 2],
        vec![0, 0],
    )
    .unwrap();
    let mut sim = Simulation::new(world, one_colour(1.0, params), particles, DT).unwrap();
    sim.step();
    let v = sim.particles().velocities();
    assert!(v[0].x < 0.0 && v[1].x > 0.0, "no repulsion: {v:?}");
}

/// Two distinct particles 1e-26 apart with `r_repel` = 2.5e-26 should repel, and `force`
/// returns -0.6 for that distance. Before amendment 1, `dx * dx` underflowed to zero in
/// `f32`, the pair was treated as coincident, and neither particle moved.
#[test]
fn pair_interacts_when_the_squared_distance_underflows() {
    let params = Params {
        r_repel: 2.5e-26,
        r_peak: 5e-26,
        r_attract: 7.5e-26,
        friction: 0.0,
        ..Params::default()
    };
    assert!(force(1e-26, 1.0, &params) < -0.5);
    let world = World::new(1e-25, 1e-25).unwrap();
    let particles = Particles::new(
        vec![Vec2::new(1e-26, 1e-26), Vec2::new(2e-26, 1e-26)],
        vec![Vec2::ZERO; 2],
        vec![0, 0],
    )
    .unwrap();
    assert_ne!(particles.positions()[0], particles.positions()[1]);
    let mut sim = Simulation::new(world, one_colour(1.0, params), particles, DT).unwrap();
    sim.step();
    let v = sim.particles().velocities();
    assert!(v[0].x < 0.0 && v[1].x > 0.0, "no repulsion: {v:?}");
}
