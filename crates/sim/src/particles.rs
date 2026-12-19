//! Particle state as a struct of arrays, and seeded spawning.

use crate::rng::spawn_fraction;
use crate::{EnergySet, Rng, RuleSet, SimError, Vec2, World};

/// The particles: position, velocity and colour index, one entry per particle in each array,
/// and the energy of each particle when the rule set of their simulation has energy rules.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Particles {
    pub(crate) positions: Vec<Vec2>,
    pub(crate) velocities: Vec<Vec2>,
    pub(crate) colours: Vec<u8>,
    /// One entry per particle under a rule set with energy rules, otherwise empty. Only a
    /// `Simulation` writes it.
    pub(crate) energy: Vec<f32>,
}

impl Particles {
    /// Builds particles from explicit arrays. The three must have equal lengths and every
    /// position and velocity component must be finite.
    ///
    /// Colours are checked against a rule set, and positions wrapped into a world, when the
    /// particles are given to a `Simulation`. The energy array is left empty: particles are
    /// built before a rule set is known, so the `Simulation` fills it.
    pub fn new(
        positions: Vec<Vec2>,
        velocities: Vec<Vec2>,
        colours: Vec<u8>,
    ) -> Result<Particles, SimError> {
        let same_length = positions.len() == velocities.len() && positions.len() == colours.len();
        let finite =
            positions.iter().all(|p| p.is_finite()) && velocities.iter().all(|v| v.is_finite());
        if same_length && finite {
            Ok(Particles {
                positions,
                velocities,
                colours,
                energy: Vec::new(),
            })
        } else {
            Err(SimError::InvalidParticles)
        }
    }

    /// Spawns `count` particles at rest, uniformly over the world, each with a random colour
    /// below `colours`.
    ///
    /// Each particle takes three draws in this order: x, y, colour.
    ///
    /// Returns `InvalidColourCount` unless `1 <= colours <= 256`, and `TooManyParticles` if
    /// memory for `count` particles cannot be reserved. Both are decided before the first
    /// draw, so a failure leaves `rng` untouched, and neither panics.
    ///
    /// The reservation catches a count whose size overflows and an allocator that refuses.
    /// It cannot catch an operating system that grants memory it does not have, so a caller
    /// taking the count from outside should also cap it.
    pub fn spawn_uniform(
        world: &World,
        count: usize,
        colours: usize,
        rng: &mut Rng,
    ) -> Result<Particles, SimError> {
        if !(1..=RuleSet::MAX_COLOURS).contains(&colours) {
            return Err(SimError::InvalidColourCount { colours });
        }
        let too_many = |_| SimError::TooManyParticles { count };
        let mut particles = Particles::default();
        particles
            .positions
            .try_reserve_exact(count)
            .map_err(too_many)?;
        particles
            .velocities
            .try_reserve_exact(count)
            .map_err(too_many)?;
        particles
            .colours
            .try_reserve_exact(count)
            .map_err(too_many)?;
        // Within the capacity reserved above, so this does not allocate.
        particles.velocities.resize(count, Vec2::ZERO);
        for _ in 0..count {
            let x = rng.next_f32() * world.width();
            let y = rng.next_f32() * world.height();
            let colour = rng.next_below(colours as u32) as u8;
            // `next_f32() * w` is always below `w` today; `wrap` keeps the in-bounds guarantee
            // if the generator's float conversion ever changes.
            particles.positions.push(world.wrap(Vec2::new(x, y)));
            particles.colours.push(colour);
        }
        Ok(particles)
    }

    /// The number of particles.
    pub fn len(&self) -> usize {
        self.positions.len()
    }

    /// True when there are no particles.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// Positions, indexed by particle.
    pub fn positions(&self) -> &[Vec2] {
        &self.positions
    }

    /// Velocities, indexed by particle.
    pub fn velocities(&self) -> &[Vec2] {
        &self.velocities
    }

    /// Colour indices, indexed by particle.
    pub fn colours(&self) -> &[u8] {
        &self.colours
    }

    /// The energy of each particle, indexed by particle, when the particles belong to a
    /// [`Simulation`](crate::Simulation) whose rule set has energy rules
    /// ([`RuleSet::energy`]). Empty otherwise: for particles that no simulation holds yet,
    /// and under a rule set without energy rules.
    ///
    /// Every value is finite. A particle starts with its colour's `initial` energy times a
    /// fraction in `(0, 1]` that depends only on its index, so particles of one colour do
    /// not all run out on the same step; a particle that changes colour later gets exactly
    /// the new colour's `initial`.
    pub fn energy(&self) -> &[f32] {
        &self.energy
    }

    /// Sets the energy array from an energy table as at the start of a run:
    /// `initial[colour] * spawn_fraction(index)` for every particle. With `None` the array
    /// is emptied. Whatever the array held is overwritten.
    ///
    /// Every colour must be below the table's length, which a `Simulation` has checked.
    pub(crate) fn fill_energy(&mut self, table: Option<&EnergySet>) {
        self.energy.clear();
        if let Some(table) = table {
            let initial = table.initial();
            self.energy.extend(
                self.colours
                    .iter()
                    .enumerate()
                    .map(|(index, &colour)| initial[colour as usize] * spawn_fraction(index)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        World::new(120.0, 80.0).unwrap()
    }

    #[test]
    fn new_keeps_the_arrays() {
        let p = Particles::new(
            vec![Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)],
            vec![Vec2::new(0.5, 0.0), Vec2::new(0.0, -0.5)],
            vec![0, 5],
        )
        .unwrap();
        assert_eq!(p.len(), 2);
        assert!(!p.is_empty());
        assert_eq!(p.positions(), &[Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)]);
        assert_eq!(p.velocities(), &[Vec2::new(0.5, 0.0), Vec2::new(0.0, -0.5)]);
        assert_eq!(p.colours(), &[0, 5]);
    }

    #[test]
    fn new_with_empty_arrays_is_empty() {
        let p = Particles::new(vec![], vec![], vec![]).unwrap();
        assert_eq!(p.len(), 0);
        assert!(p.is_empty());
        assert_eq!(p, Particles::default());
    }

    #[test]
    fn new_rejects_mismatched_lengths() {
        let two = vec![Vec2::ZERO; 2];
        let one = vec![Vec2::ZERO; 1];
        assert_eq!(
            Particles::new(two.clone(), one.clone(), vec![0, 0]),
            Err(SimError::InvalidParticles)
        );
        assert_eq!(
            Particles::new(one.clone(), two.clone(), vec![0, 0]),
            Err(SimError::InvalidParticles)
        );
        assert_eq!(
            Particles::new(two.clone(), two.clone(), vec![0]),
            Err(SimError::InvalidParticles)
        );
        assert_eq!(
            Particles::new(two.clone(), two, vec![0, 0, 0]),
            Err(SimError::InvalidParticles)
        );
    }

    #[test]
    fn new_rejects_non_finite_components() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for bad_vec in [Vec2::new(bad, 0.0), Vec2::new(0.0, bad)] {
                assert_eq!(
                    Particles::new(vec![bad_vec], vec![Vec2::ZERO], vec![0]),
                    Err(SimError::InvalidParticles)
                );
                assert_eq!(
                    Particles::new(vec![Vec2::ZERO], vec![bad_vec], vec![0]),
                    Err(SimError::InvalidParticles)
                );
            }
        }
    }

    #[test]
    fn spawn_is_reproducible_and_in_bounds() {
        let world = world();
        let a = Particles::spawn_uniform(&world, 500, 6, &mut Rng::new(2024)).unwrap();
        let b = Particles::spawn_uniform(&world, 500, 6, &mut Rng::new(2024)).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 500);
        assert_eq!(a.velocities().len(), 500);
        assert_eq!(a.colours().len(), 500);
        for p in a.positions() {
            assert!(p.x >= 0.0 && p.x < world.width(), "x = {}", p.x);
            assert!(p.y >= 0.0 && p.y < world.height(), "y = {}", p.y);
        }
        assert!(a.colours().iter().all(|c| *c < 6));
        assert!(a.velocities().iter().all(|v| *v == Vec2::ZERO));

        let c = Particles::spawn_uniform(&world, 500, 6, &mut Rng::new(2025)).unwrap();
        assert_ne!(a, c);
    }

    #[test]
    fn spawn_spreads_over_the_world_and_uses_every_colour() {
        let world = world();
        let p = Particles::spawn_uniform(&world, 2_000, 6, &mut Rng::new(1)).unwrap();
        let mut quadrants = [0usize; 4];
        for pos in p.positions() {
            let right = (pos.x >= world.width() / 2.0) as usize;
            let top = (pos.y >= world.height() / 2.0) as usize;
            quadrants[right + 2 * top] += 1;
        }
        // Expected 500 per quadrant; 400 is more than five standard deviations away.
        assert!(quadrants.iter().all(|n| *n > 400), "{quadrants:?}");
        let mut counts = [0usize; 6];
        for c in p.colours() {
            counts[*c as usize] += 1;
        }
        // Expected about 333 per colour.
        assert!(counts.iter().all(|n| *n > 250), "{counts:?}");
    }

    #[test]
    fn spawn_draws_x_then_y_then_colour() {
        let world = world();
        let p = Particles::spawn_uniform(&world, 3, 6, &mut Rng::new(31)).unwrap();
        let mut rng = Rng::new(31);
        for i in 0..3 {
            let x = rng.next_f32() * 120.0;
            let y = rng.next_f32() * 80.0;
            let colour = rng.next_below(6) as u8;
            assert_eq!(p.positions()[i], Vec2::new(x, y));
            assert_eq!(p.colours()[i], colour);
        }
    }

    #[test]
    fn spawn_of_zero_particles_is_empty_and_draws_nothing() {
        let mut rng = Rng::new(4);
        let untouched = rng.clone();
        let p = Particles::spawn_uniform(&world(), 0, 6, &mut rng).unwrap();
        assert!(p.is_empty());
        assert_eq!(p, Particles::default());
        assert_eq!(rng, untouched);
    }

    #[test]
    fn spawn_with_one_colour_gives_colour_zero() {
        let p = Particles::spawn_uniform(&world(), 50, 1, &mut Rng::new(4)).unwrap();
        assert!(p.colours().iter().all(|c| *c == 0));
    }

    #[test]
    fn spawn_with_256_colours_fits_in_u8() {
        let p = Particles::spawn_uniform(&world(), 5_000, 256, &mut Rng::new(4)).unwrap();
        assert!(p.colours().iter().any(|c| *c >= 128));
        assert!(p.colours().iter().any(|c| *c < 128));
    }

    #[test]
    fn spawn_rejects_bad_colour_counts_without_drawing() {
        let mut rng = Rng::new(4);
        let untouched = rng.clone();
        for colours in [0, 257, 1_000] {
            assert_eq!(
                Particles::spawn_uniform(&world(), 10, colours, &mut rng),
                Err(SimError::InvalidColourCount { colours })
            );
        }
        assert_eq!(rng, untouched);
    }

    #[test]
    fn spawn_of_an_absurd_count_fails_without_panicking_or_drawing() {
        let mut rng = Rng::new(4);
        let untouched = rng.clone();
        // `usize::MAX` overflows the size of every array; `usize::MAX / 8` overflows the
        // 8-byte position and velocity arrays (above `isize::MAX` bytes) but not the colours.
        for count in [usize::MAX, usize::MAX / 8] {
            let result = Particles::spawn_uniform(&world(), count, 6, &mut rng);
            assert_eq!(result, Err(SimError::TooManyParticles { count }));
            let message = result.unwrap_err().to_string();
            assert!(message.contains(&count.to_string()), "{message:?}");
        }
        assert_eq!(rng, untouched);
    }

    #[test]
    fn spawn_reports_a_bad_colour_count_before_an_absurd_count() {
        let mut rng = Rng::new(4);
        let untouched = rng.clone();
        assert_eq!(
            Particles::spawn_uniform(&world(), usize::MAX, 0, &mut rng),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        assert_eq!(rng, untouched);
    }

    #[test]
    fn spawn_fills_all_three_arrays_and_leaves_every_particle_at_rest() {
        let p = Particles::spawn_uniform(&world(), 777, 6, &mut Rng::new(4)).unwrap();
        assert_eq!(p.positions.len(), 777);
        assert_eq!(p.velocities.len(), 777);
        assert_eq!(p.colours.len(), 777);
        assert!(p.velocities.iter().all(|v| *v == Vec2::ZERO));
    }

    #[test]
    fn spawn_stays_in_bounds_in_tiny_and_huge_worlds() {
        for size in [1e-3_f32, 1e30] {
            let world = World::new(size, size).unwrap();
            let p = Particles::spawn_uniform(&world, 1_000, 6, &mut Rng::new(6)).unwrap();
            for pos in p.positions() {
                assert!(pos.x >= 0.0 && pos.x < size && pos.y >= 0.0 && pos.y < size);
            }
        }
    }
}
