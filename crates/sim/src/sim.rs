//! The simulation: a world, a rule set, the particles, and the fixed-timestep step.

use crate::rng::chance;
use crate::{
    AdaptationStatus, EnergySet, MetricsConfig, NeighbourSearch, Particles, Rng, RuleSet, SimError,
    SpatialGrid, Vec2, World, measure,
};

/// A conversion decided in a step and not yet applied.
#[derive(Debug, Clone, Copy)]
struct Pending {
    /// The particle that is converted.
    target: usize,
    /// The colour it becomes.
    to: u8,
    /// The particle that converts it: the nearest converter whose draw succeeded.
    by: usize,
    /// The energy the rule credits to `by`. Read only under a rule set with energy rules.
    gain: f32,
}

/// The state of the adaptation controller. It exists exactly while the authored rule set has
/// an adaptation.
#[derive(Debug, Clone)]
struct Control {
    /// The integral part of the controller, in `f64` as the control law returns it.
    integral: f64,
    /// The bias in force, and the last reading.
    status: AdaptationStatus,
    /// The authored rule set at the bias in force: what the forces are computed from.
    in_force: RuleSet,
}

impl Control {
    /// The state for running `rules`, or `None` when they have no adaptation. A `previous`
    /// state is carried on, with its integral and bias clamped to the new limit; without one
    /// the controller starts at bias 0 with no reading.
    fn for_rules(
        rules: &RuleSet,
        previous: Option<&Control>,
    ) -> Result<Option<Box<Control>>, SimError> {
        let Some(adaptation) = rules.adaptation() else {
            return Ok(None);
        };
        let limit = adaptation.bias_limit;
        let (integral, reading, bias) = previous.map_or((0.0, None, 0.0), |old| {
            (
                old.integral.clamp(-f64::from(limit), f64::from(limit)),
                old.status.reading,
                old.status.bias.clamp(-limit, limit),
            )
        });
        Ok(Some(Box::new(Control {
            integral,
            status: AdaptationStatus { reading, bias },
            in_force: rules.adapted(bias)?,
        })))
    }
}

/// A running simulation. It owns its rule set and its timestep, so neither can vary from
/// step to step by accident.
///
/// `N` is the neighbour search. The default, [`SpatialGrid`], is what [`Simulation::new`]
/// uses, so most code never names the parameter. [`AllPairs`](crate::AllPairs) is the slow
/// reference; a simulation built on it with [`Simulation::with_search`] reaches the same state
/// bit for bit.
#[derive(Debug, Clone)]
pub struct Simulation<N: NeighbourSearch = SpatialGrid> {
    world: World,
    /// The rules as authored. The adaptation never writes them.
    rules: RuleSet,
    /// Boxed so that a simulation without an adaptation carries one word.
    control: Option<Box<Control>>,
    particles: Particles,
    dt: f32,
    search: N,
    /// Scratch buffer for the force sums, reused across steps.
    forces: Vec<Vec2>,
    /// Scratch buffer for the conversions decided in a step: at most one entry per particle,
    /// in ascending order of the target. Empty between steps, and never touched by a rule
    /// set without conversions.
    pending: Vec<Pending>,
    /// The seed of the conversion draws. It is not a generator: nothing advances it.
    chance_seed: u64,
    steps: u64,
    /// Conversions applied since construction.
    converted: u64,
    /// Starvations since construction.
    starved: u64,
}

impl Simulation<SpatialGrid> {
    /// Builds a simulation that uses the spatial-grid neighbour search.
    /// See [`Simulation::with_search`] for the checks.
    pub fn new(
        world: World,
        rules: RuleSet,
        particles: Particles,
        dt: f32,
    ) -> Result<Self, SimError> {
        Self::with_search(world, rules, particles, dt, SpatialGrid::new())
    }

    /// Spawns `count` particles from `Rng::new(seed)` and builds the simulation.
    ///
    /// The result is the same, bit for bit, as [`Particles::spawn_uniform`] with
    /// `rules.colours()` colours and a fresh `Rng::new(seed)`, followed by
    /// [`Simulation::new`]. Nothing else draws from that generator. The chance seed (see
    /// [`Simulation::with_chance_seed`]) is set to `seed`.
    ///
    /// The timestep is checked before anything is allocated, so a bad `dt` returns
    /// `InvalidTimestep` whatever `count` is. A `count` too large to reserve memory for
    /// returns `TooManyParticles`.
    pub fn from_seed(
        world: World,
        rules: RuleSet,
        count: usize,
        dt: f32,
        seed: u64,
    ) -> Result<Self, SimError> {
        check_timestep(dt)?;
        let mut rng = Rng::new(seed);
        let particles = Particles::spawn_uniform(&world, count, rules.colours(), &mut rng)?;
        Ok(Self::new(world, rules, particles, dt)?.with_chance_seed(seed))
    }
}

impl<N: NeighbourSearch> Simulation<N> {
    /// Builds a simulation with an explicit neighbour search.
    ///
    /// Returns `InvalidTimestep` unless `dt` is a normal number (so not NaN, infinite, zero
    /// or subnormal) greater than zero, and `ColourOutOfRange` unless every particle colour
    /// is below `rules.colours()`. The timestep is checked first. Every
    /// position is passed through `world.wrap`, so positions are in range from step 0.
    ///
    /// The energy of the particles is set from the rule set, whatever `particles` carried:
    /// with energy rules ([`RuleSet::energy`]) each particle gets its colour's `initial`
    /// energy times a fraction in `(0, 1]` that depends only on its index; without them
    /// [`Particles::energy`] is empty. So particles taken from a running simulation start
    /// again with spawn energy: resuming a run from a mid-run state is not supported.
    ///
    /// The chance seed starts at 0; see [`Simulation::with_chance_seed`].
    pub fn with_search(
        world: World,
        rules: RuleSet,
        mut particles: Particles,
        dt: f32,
        search: N,
    ) -> Result<Self, SimError> {
        check_timestep(dt)?;
        check_colours(&particles, &rules)?;
        let control = Control::for_rules(&rules, None)?;
        for position in &mut particles.positions {
            *position = world.wrap(*position);
        }
        particles.fill_energy(rules.energy());
        Ok(Simulation {
            world,
            rules,
            control,
            particles,
            dt,
            search,
            forces: Vec::new(),
            pending: Vec::new(),
            chance_seed: 0,
            steps: 0,
            converted: 0,
            starved: 0,
        })
    }

    /// The same simulation with the chance seed replaced.
    ///
    /// The chance seed decides the conversion draws and nothing else: with a rule set
    /// without conversions it has no effect. Each draw is a function of this seed, the step
    /// count, and the indices of the two particles, so two simulations with equal state,
    /// rules and chance seed convert the same particles whatever neighbour search they use.
    /// [`Simulation::from_seed`] sets it to its seed; the other constructors set 0. It
    /// survives [`Simulation::set_rules`].
    pub fn with_chance_seed(mut self, seed: u64) -> Self {
        self.chance_seed = seed;
        self
    }

    /// The seed of the conversion draws. See [`Simulation::with_chance_seed`].
    pub fn chance_seed(&self) -> u64 {
        self.chance_seed
    }

    /// Advances the simulation by one timestep. Never fails and never produces a non-finite
    /// value: every input was validated on the way in.
    ///
    /// The order of operations follows the design (section 1.3) literally. All forces are
    /// computed from the old state before any particle moves.
    ///
    /// With conversion rules (design 07, section 3.1), a particle `i` is converted by a
    /// particle `j` when a rule exists for `by = colour[j]`, `from = colour[i]`, the two are
    /// closer than the contact radius (coincident particles are in contact), and the draw
    /// for this step and this ordered pair is below the rule's probability. Of the `j` that
    /// succeed the nearest wins, and of several at exactly the same distance the lowest
    /// index. Every decision reads the colours the step started with, so conversions are
    /// simultaneous, and the new colours are written after the move: forces in this step use
    /// the old colours, and a converted particle keeps its position and velocity.
    ///
    /// A particle whose colour no rule converts takes exactly the arithmetic of a rule set
    /// without conversions.
    ///
    /// With energy rules (design 07, section 12.1), three passes follow the move, in this
    /// order. No decision above reads energy, and the passes read the colours the step
    /// started with.
    ///
    /// 1. **Credit.** For each conversion decided in this step, in ascending order of the
    ///    converted particle, the converter's energy rises by the rule's `gain`, held at
    ///    `f32::MAX`.
    /// 2. **Drain and starve.** Every particle that is not being converted, and whose colour
    ///    has a positive `drain`, loses `drain * dt`. If that leaves it at zero or below, it
    ///    takes its colour's `starve_to` colour and that colour's `initial` energy, and
    ///    [`Simulation::starved`] rises by one.
    /// 3. **Convert.** Each converted particle takes its new colour and that colour's
    ///    `initial` energy, and [`Simulation::converted`] rises by one.
    ///
    /// So a particle that eats on its last energy survives; a conversion wins over a
    /// starvation due in the same step, and that starvation is not counted; a particle that
    /// starves in a step still converts others in it; and a gain credited to a particle that
    /// is itself converted is lost. A colour with a `drain` of zero never starves.
    ///
    /// Without energy rules the new colours are written and nothing else happens: the step
    /// takes the same arithmetic as before energy existed, and [`Particles::energy`] stays
    /// empty.
    ///
    /// With an adaptation (design 08, section 3), a step whose new step count is a multiple of
    /// `every` ends by measuring the share of clustered particles, with the cluster definition
    /// [`MetricsConfig::for_params`] gives for the authored parameters. The controller turns
    /// the reading into a bias, and from the next step on every weight is the authored weight
    /// plus that bias, clamped to `[-1, 1]`. Steps before the first reading use the authored
    /// weights.
    pub fn step(&mut self) {
        let params = *self.rules.params();
        let n = self.particles.len();

        // 1. Let the search see the positions this step reads.
        self.search
            .prepare(&self.world, &self.particles.positions, params.r_attract);

        // 2. Force sums and conversion decisions. Reads only the old state, writes only
        //    `forces` and `pending`.
        self.forces.resize(n, Vec2::ZERO);
        let world = &self.world;
        let rules = match &self.control {
            None => &self.rules,
            Some(control) => &control.in_force,
        };
        let search = &self.search;
        let positions = &self.particles.positions;
        let colours = &self.particles.colours;
        let pending = &mut self.pending;
        let (chance_seed, step) = (self.chance_seed, self.steps);
        // Never read without conversions: `conversion_row` is then `None` for every colour.
        let contact = rules.conversions().map_or(0.0, |c| c.radius());
        pending.clear();
        for (i, slot) in self.forces.iter_mut().enumerate() {
            let row = rules.row(colours[i]);
            let mut sum = Vec2::ZERO;
            let mut last: Option<usize> = None;
            match rules.conversion_row(colours[i]) {
                // Nothing converts this colour: the pass as it was before conversions.
                None => search.for_each_candidate(i, |j| {
                    assert_ascending(i, j, &mut last);
                    if j == i {
                        return;
                    }
                    let (dv, d) = separation(world, positions[i], positions[j]);
                    if d == 0.0 || d >= params.r_attract {
                        return;
                    }
                    let f = crate::force(d, row[colours[j] as usize], &params);
                    sum += Vec2::new(dv.x / d, dv.y / d) * f;
                }),
                Some(converters) => {
                    // The distance and new colour of the nearest converter that succeeded,
                    // and beside them its index and its rule's gain.
                    let mut best: Option<(f32, u8)> = None;
                    let mut winner = (0_usize, 0.0_f32);
                    search.for_each_candidate(i, |j| {
                        assert_ascending(i, j, &mut last);
                        if j == i {
                            return;
                        }
                        let (dv, d) = separation(world, positions[i], positions[j]);
                        // Before the force's early return: coincident particles are in
                        // contact. `j` ascends, so replacing only on a strictly smaller
                        // distance gives an exact tie to the lower index. A `j` that is not
                        // nearer than the best cannot win, so its draw is not taken; the
                        // draw holds no state, so skipping it changes nothing.
                        if d < contact
                            && let Some(outcome) = converters[colours[j] as usize]
                            && best.is_none_or(|(nearest, _)| d < nearest)
                            && chance(chance_seed, step, i, j) < outcome.probability
                        {
                            best = Some((d, outcome.to));
                            winner = (j, outcome.gain);
                        }
                        if d == 0.0 || d >= params.r_attract {
                            return;
                        }
                        let f = crate::force(d, row[colours[j] as usize], &params);
                        sum += Vec2::new(dv.x / d, dv.y / d) * f;
                    });
                    if let Some((_, to)) = best {
                        pending.push(Pending {
                            target: i,
                            to,
                            by: winner.0,
                            gain: winner.1,
                        });
                    }
                }
            }
            *slot = sum;
        }

        // 3. Friction factor, once per step.
        let damp = damping(params.friction, self.dt);

        // 4. Integrate each particle in place from its own state and its own force.
        let dt = self.dt;
        let (w, h) = (world.width(), world.height());
        let state = self
            .particles
            .positions
            .iter_mut()
            .zip(self.particles.velocities.iter_mut())
            .zip(self.forces.iter());
        for ((position, velocity), force) in state {
            let accelerated = Vec2::new(
                accelerate(velocity.x, force.x, params.force_strength, dt),
                accelerate(velocity.y, force.y, params.force_strength, dt),
            );
            let v = limit_speed(accelerated * damp, params.max_speed);
            let disp = Vec2::new(
                (v.x * dt).clamp(-f32::MAX, f32::MAX),
                (v.y * dt).clamp(-f32::MAX, f32::MAX),
            );
            *velocity = v;
            *position = world.wrap(*position + Vec2::new(disp.x % w, disp.y % h));
        }

        // 5. Conversions take effect after the move, all at once; with energy rules, so do
        //    the credits and the starvations.
        match self.rules.energy() {
            None => {
                for entry in self.pending.iter() {
                    self.particles.colours[entry.target] = entry.to;
                }
            }
            Some(table) => {
                self.starved += settle_energy(&mut self.particles, &self.pending, table, dt);
            }
        }
        self.converted += self.pending.len() as u64;
        self.pending.clear();

        // 6.
        self.steps += 1;

        // 7. The new weights apply from the next step.
        if self.control.is_some() {
            self.adapt();
        }
    }

    /// Takes a reading and applies the controller's answer, if a reading is due at the
    /// current step count. Does nothing without an adaptation.
    ///
    /// Kept out of line so the step of a rule set without an adaptation is the code it was.
    #[inline(never)]
    fn adapt(&mut self) {
        let Some(adaptation) = self.rules.adaptation() else {
            return;
        };
        if !self.steps.is_multiple_of(u64::from(adaptation.every)) {
            return;
        }
        let config = MetricsConfig::for_params(self.rules.params());
        let reading = measure(self, &config).clustered_fraction;
        let period = f64::from(adaptation.every) * f64::from(self.dt);
        if let Some(control) = self.control.as_deref_mut() {
            let (integral, bias) = adaptation.update(control.integral, reading, period);
            control.integral = integral;
            control.status = AdaptationStatus {
                reading: Some(reading),
                bias,
            };
            control.in_force.rebias(&self.rules, bias);
        }
    }

    /// The particles in their current state.
    pub fn particles(&self) -> &Particles {
        &self.particles
    }

    /// The world.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The rule set as authored: the one given at construction or to the last successful
    /// [`Simulation::set_rules`]. An adaptation never changes it; the weights it makes of it
    /// are [`Simulation::matrix_in_force`].
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    /// What the adaptation controller last measured and the bias in force, or `None` when the
    /// rule set has no adaptation.
    pub fn adaptation(&self) -> Option<AdaptationStatus> {
        self.control.as_deref().map(|control| control.status)
    }

    /// The weights the next step uses, in row-major order: the authored matrix, or, with an
    /// adaptation, the authored matrix with the bias in force added and clamped to `[-1, 1]`.
    pub fn matrix_in_force(&self) -> &[f32] {
        match &self.control {
            None => self.rules.matrix(),
            Some(control) => control.in_force.matrix(),
        }
    }

    /// Replaces the rule set. Returns `ColourOutOfRange`, leaving the old rules and the
    /// energies in place, unless every particle colour is below `rules.colours()`.
    ///
    /// What happens to the particles' energy depends on the new rules:
    ///
    /// - without energy rules, the energy array is emptied;
    /// - with energy rules and an empty array (the old rules had none), it is filled as at
    ///   the start of a run, from the colours the particles have now;
    /// - with energy rules and a filled array, it is kept as it is, whatever the new table
    ///   says.
    ///
    /// What happens to the adaptation controller depends on both rule sets:
    ///
    /// - old and new have an adaptation: the controller's integral, bias and last reading are
    ///   kept, the first two clamped to the new `bias_limit`, and the new authored weights
    ///   get that bias at once;
    /// - the new rules have none: its state is dropped and the authored matrix applies;
    /// - only the new rules have one: it starts at bias 0 with no reading.
    ///
    /// Readings stay due at multiples of `every` of the step count, not of the steps since
    /// this call.
    ///
    /// The counters ([`Simulation::converted`], [`Simulation::starved`]), the step count and
    /// the chance seed are kept.
    pub fn set_rules(&mut self, rules: RuleSet) -> Result<(), SimError> {
        check_colours(&self.particles, &rules)?;
        let control = Control::for_rules(&rules, self.control.as_deref())?;
        match rules.energy() {
            None => self.particles.fill_energy(None),
            Some(table) if self.particles.energy.is_empty() => {
                self.particles.fill_energy(Some(table));
            }
            Some(_) => {}
        }
        self.rules = rules;
        self.control = control;
        Ok(())
    }

    /// The fixed timestep.
    pub fn dt(&self) -> f32 {
        self.dt
    }

    /// How many steps have been taken.
    pub fn step_count(&self) -> u64 {
        self.steps
    }

    /// How many conversions have been applied since construction, with or without energy
    /// rules. A particle converted in a step counts once, however many converters reached it.
    pub fn converted(&self) -> u64 {
        self.converted
    }

    /// How many starvations have happened since construction: a particle whose energy ran
    /// out and which took its colour's `starve_to` colour, also when that is its own colour.
    /// Always 0 under rules without energy.
    pub fn starved(&self) -> u64 {
        self.starved
    }
}

/// The energy passes of a step, after the move (design 07, section 12.1): credit, drain and
/// starve, convert. Returns the number of starvations.
///
/// `pending` is in ascending order of the target, and `particles.energy` has one entry per
/// particle. Every pass either walks `pending` in order or writes a particle's own slot, so
/// the result does not depend on the neighbour search. The colours read are those the step
/// started with: the starve pass reads a particle's colour before writing it, and the
/// conversions are written last.
///
/// Kept out of line so the step of a rule set without energy rules is the code it was.
#[inline(never)]
fn settle_energy(
    particles: &mut Particles,
    pending: &[Pending],
    table: &EnergySet,
    dt: f32,
) -> u64 {
    let (initial, drain, starve_to) = (table.initial(), table.drain(), table.starve_to());
    let colours = &mut particles.colours;
    let energy = &mut particles.energy;
    debug_assert_eq!(energy.len(), colours.len());

    // Credit. Several conversions by one particle add up in ascending target order. The
    // sum of two finite values is never NaN; `min` brings an overflow back to a finite value.
    for entry in pending {
        let level = &mut energy[entry.by];
        *level = (*level + entry.gain).min(f32::MAX);
    }

    // Drain and starve, skipping the particles that are being converted: a cursor over the
    // ascending targets finds them without a lookup.
    let mut starved = 0;
    let mut targets = pending.iter().map(|entry| entry.target).peekable();
    for (i, (colour, level)) in colours.iter_mut().zip(energy.iter_mut()).enumerate() {
        if targets.peek() == Some(&i) {
            targets.next();
            continue;
        }
        let from = *colour as usize;
        if drain[from] > 0.0 {
            // `drain * dt` may overflow to infinity; the level is finite, so the result is
            // then negative infinity, never NaN, and the reset below makes it finite again.
            *level -= drain[from] * dt;
            if *level <= 0.0 {
                let to = starve_to[from];
                // `to < colours <= 256`, checked when the table entered the rule set.
                *colour = to as u8;
                *level = initial[to];
                starved += 1;
            }
        }
    }

    // Convert. The reset discards a credit the particle received above.
    for entry in pending {
        colours[entry.target] = entry.to;
        energy[entry.target] = initial[entry.to as usize];
    }
    starved
}

/// The neighbour contract: strictly ascending, so no repeats. A search that breaks it would
/// give a wrong force sum without any other symptom.
#[inline(always)]
fn assert_ascending(i: usize, j: usize, last: &mut Option<usize>) {
    debug_assert!(
        last.is_none_or(|prev| j > prev),
        "neighbour search visited {j} after {last:?} for particle {i}"
    );
    *last = Some(j);
}

/// The shortest displacement from `from` to `to` and its length.
///
/// The length is computed in `f64` (design amendment 7.1): the `f32` squares overflow for far
/// pairs and underflow to zero for very close ones, and either would drop the pair.
#[inline(always)]
fn separation(world: &World, from: Vec2, to: Vec2) -> (Vec2, f32) {
    let dv = world.delta(from, to);
    let (dx, dy) = (dv.x as f64, dv.y as f64);
    (dv, (dx * dx + dy * dy).sqrt() as f32)
}

/// Checks that the timestep is a normal number greater than zero.
fn check_timestep(dt: f32) -> Result<(), SimError> {
    if dt.is_normal() && dt > 0.0 {
        Ok(())
    } else {
        Err(SimError::InvalidTimestep { value: dt })
    }
}

/// Checks that every particle colour indexes into the rule set's matrix.
fn check_colours(particles: &Particles, rules: &RuleSet) -> Result<(), SimError> {
    let colours = rules.colours();
    if particles.colours.iter().all(|c| (*c as usize) < colours) {
        Ok(())
    } else {
        Err(SimError::ColourOutOfRange)
    }
}

/// The factor velocities are multiplied by each step.
///
/// This is the only call in the core that is not an IEEE-exact operation: `exp` comes from
/// the platform maths library. It is kept in this one function so a portable implementation
/// can be swapped in if determinism across machines is ever required.
fn damping(friction: f32, dt: f32) -> f32 {
    (-(friction * dt)).exp()
}

/// One velocity component after the force is applied: strength first, then `dt`, so that a
/// zero force stays zero even when `strength * dt` would overflow. The clamp keeps an
/// overflowed component finite so that damping to zero cannot produce `inf * 0`.
fn accelerate(v: f32, force: f32, strength: f32, dt: f32) -> f32 {
    let v = v + (force * strength) * dt;
    v.clamp(-f32::MAX, f32::MAX)
}

/// Scales `v` down to length `max` if it is longer. The length is computed in `f64` so the
/// squares cannot overflow.
fn limit_speed(v: Vec2, max: f32) -> Vec2 {
    let (x, y, m) = (v.x as f64, v.y as f64, max as f64);
    let s2 = x * x + y * y;
    if s2 > m * m {
        let k = m / s2.sqrt();
        Vec2::new((x * k) as f32, (y * k) as f32)
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Params;

    const DT: f32 = 1.0 / 60.0;

    fn world() -> World {
        World::new(100.0, 100.0).unwrap()
    }

    /// One colour with the given self-weight.
    fn one_colour(weight: f32, params: Params) -> RuleSet {
        RuleSet::new(1, vec![weight], params).unwrap()
    }

    fn frictionless() -> Params {
        Params {
            friction: 0.0,
            ..Params::default()
        }
    }

    /// Radii small enough that two particles 2 apart sit exactly at `r_peak`.
    fn short_range() -> Params {
        Params {
            r_repel: 0.0,
            r_peak: 2.0,
            r_attract: 10.0,
            friction: 0.0,
            ..Params::default()
        }
    }

    fn at_rest(positions: Vec<Vec2>, colours: Vec<u8>) -> Particles {
        let velocities = vec![Vec2::ZERO; positions.len()];
        Particles::new(positions, velocities, colours).unwrap()
    }

    fn speed(v: Vec2) -> f64 {
        (v.x as f64).hypot(v.y as f64)
    }

    fn assert_close(actual: f32, expected: f32, relative: f32) {
        let tolerance = expected.abs() * relative;
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} is not within {relative} (relative) of {expected}"
        );
    }

    // --- limit_speed, damping, accelerate ---

    #[test]
    fn limit_speed_leaves_slow_vectors_unchanged() {
        assert_eq!(
            limit_speed(Vec2::new(3.0, -4.0), 200.0),
            Vec2::new(3.0, -4.0)
        );
        assert_eq!(limit_speed(Vec2::ZERO, 200.0), Vec2::ZERO);
        // Exactly at the cap is not above it.
        assert_eq!(limit_speed(Vec2::new(3.0, 4.0), 5.0), Vec2::new(3.0, 4.0));
    }

    #[test]
    fn limit_speed_scales_fast_vectors_to_the_cap() {
        let v = limit_speed(Vec2::new(300.0, -400.0), 200.0);
        assert_close(v.x, 120.0, 1e-6);
        assert_close(v.y, -160.0, 1e-6);
        assert!((speed(v) - 200.0).abs() < 1e-4);
    }

    #[test]
    fn limit_speed_handles_f32_max_components() {
        let v = limit_speed(Vec2::new(f32::MAX, -f32::MAX), 200.0);
        assert!(v.is_finite());
        assert_close(v.x, 141.421_36, 1e-6);
        assert_close(v.y, -141.421_36, 1e-6);

        let unchanged = limit_speed(Vec2::new(f32::MAX, 0.0), f32::MAX);
        assert_eq!(unchanged, Vec2::new(f32::MAX, 0.0));

        let diagonal = limit_speed(Vec2::new(f32::MAX, f32::MAX), f32::MAX);
        assert!(diagonal.is_finite());
        assert!(speed(diagonal) <= f32::MAX as f64 * (1.0 + 1e-6));
    }

    #[test]
    fn limit_speed_with_zero_cap_gives_zero() {
        assert_eq!(limit_speed(Vec2::new(3.0, -4.0), 0.0), Vec2::ZERO);
        assert_eq!(limit_speed(Vec2::new(f32::MAX, f32::MAX), 0.0), Vec2::ZERO);
        assert_eq!(limit_speed(Vec2::ZERO, 0.0), Vec2::ZERO);
    }

    #[test]
    fn damping_is_one_without_friction_and_zero_when_the_product_overflows() {
        assert_eq!(damping(0.0, DT), 1.0);
        assert_eq!(damping(f32::MAX, 1e30), 0.0);
        assert_close(damping(2.0, 0.5), (-1.0_f32).exp(), 1e-6);
    }

    #[test]
    fn accelerate_keeps_a_zero_force_zero_when_strength_times_dt_overflows() {
        assert_eq!(accelerate(0.0, 0.0, f32::MAX, 1e30), 0.0);
        assert_eq!(accelerate(5.0, 0.0, f32::MAX, 1e30), 5.0);
        assert_eq!(accelerate(0.0, 1.0, f32::MAX, 1e30), f32::MAX);
        assert_eq!(accelerate(0.0, -1.0, f32::MAX, 1e30), -f32::MAX);
    }

    // --- construction ---

    #[test]
    fn new_starts_at_step_zero_and_keeps_its_inputs() {
        let rules = one_colour(0.5, Params::default());
        let particles = at_rest(vec![Vec2::new(10.0, 20.0)], vec![0]);
        let sim = Simulation::new(world(), rules.clone(), particles.clone(), DT).unwrap();
        assert_eq!(sim.step_count(), 0);
        assert_eq!(sim.dt(), DT);
        assert_eq!(sim.world(), &world());
        assert_eq!(sim.rules(), &rules);
        assert_eq!(sim.particles(), &particles);
    }

    #[test]
    fn construction_wraps_positions_into_the_world() {
        let particles = at_rest(
            vec![
                Vec2::new(150.0, -10.0),
                Vec2::new(100.0, 100.0),
                Vec2::new(-1e-9, 5.0),
            ],
            vec![0, 0, 0],
        );
        let sim =
            Simulation::new(world(), one_colour(0.0, Params::default()), particles, DT).unwrap();
        assert_eq!(
            sim.particles().positions(),
            &[
                Vec2::new(50.0, 90.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 5.0)
            ]
        );
    }

    #[test]
    fn construction_rejects_bad_timesteps() {
        for dt in [0.0, -0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let result = Simulation::new(
                world(),
                one_colour(0.0, Params::default()),
                Particles::default(),
                dt,
            );
            // The payload can be NaN, which is not equal to itself, so compare by bits.
            assert!(
                matches!(
                    result,
                    Err(SimError::InvalidTimestep { value }) if value.to_bits() == dt.to_bits()
                ),
                "dt = {dt}"
            );
        }
    }

    #[test]
    fn construction_rejects_subnormal_timesteps_and_accepts_the_smallest_normal() {
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        assert!(largest_subnormal > 0.0 && !largest_subnormal.is_normal());
        let build = |dt: f32| {
            Simulation::new(
                world(),
                one_colour(0.0, Params::default()),
                at_rest(vec![Vec2::new(1.0, 2.0)], vec![0]),
                dt,
            )
        };
        for dt in [f32::from_bits(1), 1e-40, largest_subnormal] {
            let error = build(dt).err();
            assert_eq!(
                error,
                Some(SimError::InvalidTimestep { value: dt }),
                "dt = {dt:e}"
            );
        }
        let message = build(f32::from_bits(1)).unwrap_err().to_string();
        assert!(message.contains("1e-45"), "{message:?}");

        let mut sim = build(f32::MIN_POSITIVE).unwrap();
        assert_eq!(sim.dt(), f32::MIN_POSITIVE);
        sim.step();
        assert_eq!(sim.step_count(), 1);
        assert!(sim.particles().positions()[0].is_finite());
    }

    #[test]
    fn a_bad_timestep_is_reported_before_an_out_of_range_colour() {
        let result = Simulation::new(
            world(),
            one_colour(0.0, Params::default()),
            at_rest(vec![Vec2::ZERO], vec![7]),
            0.0,
        );
        assert_eq!(result.err(), Some(SimError::InvalidTimestep { value: 0.0 }));
    }

    // --- from_seed ---

    #[test]
    fn from_seed_equals_spawn_then_new_bit_for_bit() {
        let world = World::new(400.0, 300.0).unwrap();
        for (seed, colours, count) in [(1, 6, 300), (42, 3, 257), (u64::MAX, 1, 50), (0, 256, 1)] {
            let rules = RuleSet::random(colours, Params::default(), &mut Rng::new(99)).unwrap();

            let mut rng = Rng::new(seed);
            let particles = Particles::spawn_uniform(&world, count, colours, &mut rng).unwrap();
            let mut by_hand = Simulation::new(world, rules.clone(), particles, DT).unwrap();
            let mut built = Simulation::from_seed(world, rules.clone(), count, DT, seed).unwrap();

            assert_eq!(built.world(), &world);
            assert_eq!(built.rules(), &rules);
            assert_eq!(built.dt().to_bits(), DT.to_bits());
            assert_eq!(built.step_count(), 0);
            assert_eq!(built.particles().len(), count);
            for steps in [0, 25] {
                for _ in 0..steps {
                    built.step();
                    by_hand.step();
                }
                assert_same_bits(built.particles(), by_hand.particles());
            }
        }
    }

    /// Compares by bit pattern, which `==` does not: it treats `0.0` and `-0.0` as equal.
    fn assert_same_bits(a: &Particles, b: &Particles) {
        let bits = |v: &[Vec2]| -> Vec<(u32, u32)> {
            v.iter().map(|p| (p.x.to_bits(), p.y.to_bits())).collect()
        };
        assert_eq!(bits(a.positions()), bits(b.positions()));
        assert_eq!(bits(a.velocities()), bits(b.velocities()));
        assert_eq!(a.colours(), b.colours());
    }

    #[test]
    fn from_seed_depends_on_the_seed() {
        let rules = one_colour(0.5, Params::default());
        let a = Simulation::from_seed(world(), rules.clone(), 100, DT, 1).unwrap();
        let b = Simulation::from_seed(world(), rules.clone(), 100, DT, 1).unwrap();
        let c = Simulation::from_seed(world(), rules, 100, DT, 2).unwrap();
        assert_eq!(a.particles(), b.particles());
        assert_ne!(a.particles(), c.particles());
    }

    #[test]
    fn from_seed_with_no_particles_is_empty() {
        let sim =
            Simulation::from_seed(world(), one_colour(0.5, Params::default()), 0, DT, 1).unwrap();
        assert!(sim.particles().is_empty());
    }

    #[test]
    fn from_seed_rejects_a_bad_timestep_before_allocating() {
        // With a count this large, spawning fails. Getting `InvalidTimestep` and not
        // `TooManyParticles` shows the timestep was checked first.
        for dt in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::from_bits(1), 1e-40] {
            for count in [0, 10, usize::MAX] {
                let result = Simulation::from_seed(
                    world(),
                    one_colour(0.0, Params::default()),
                    count,
                    dt,
                    1,
                );
                assert!(
                    matches!(
                        result,
                        Err(SimError::InvalidTimestep { value }) if value.to_bits() == dt.to_bits()
                    ),
                    "dt = {dt:e}, count = {count}"
                );
            }
        }
    }

    #[test]
    fn from_seed_rejects_an_absurd_count_without_panicking() {
        for count in [usize::MAX, usize::MAX / 8] {
            let result =
                Simulation::from_seed(world(), one_colour(0.0, Params::default()), count, DT, 1);
            assert_eq!(result.err(), Some(SimError::TooManyParticles { count }));
        }
    }

    #[test]
    fn construction_rejects_out_of_range_colours() {
        let rules = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        let particles = at_rest(vec![Vec2::ZERO; 3], vec![0, 1, 2]);
        let result = Simulation::new(world(), rules.clone(), particles, DT);
        assert_eq!(result.err(), Some(SimError::ColourOutOfRange));

        let in_range = at_rest(vec![Vec2::ZERO; 2], vec![0, 1]);
        assert!(Simulation::new(world(), rules, in_range, DT).is_ok());
    }

    #[test]
    fn set_rules_rejects_too_few_colours_and_keeps_the_old_rules() {
        let three = RuleSet::new(3, vec![0.25; 9], Params::default()).unwrap();
        let particles = at_rest(vec![Vec2::ZERO; 3], vec![0, 1, 2]);
        let mut sim = Simulation::new(world(), three.clone(), particles, DT).unwrap();

        let two = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        assert_eq!(sim.set_rules(two), Err(SimError::ColourOutOfRange));
        assert_eq!(sim.rules(), &three);

        let four = RuleSet::new(4, vec![-0.5; 16], Params::default()).unwrap();
        assert_eq!(sim.set_rules(four.clone()), Ok(()));
        assert_eq!(sim.rules(), &four);
    }

    #[test]
    fn set_rules_changes_the_forces_of_the_next_step() {
        let particles = at_rest(
            vec![Vec2::new(40.0, 50.0), Vec2::new(42.0, 50.0)],
            vec![0, 0],
        );
        let mut sim =
            Simulation::new(world(), one_colour(1.0, short_range()), particles, DT).unwrap();
        sim.set_rules(one_colour(-1.0, short_range())).unwrap();
        sim.step();
        // Weight -1 at r_peak repels: the left particle moves left.
        assert!(sim.particles().velocities()[0].x < 0.0);
        assert!(sim.particles().velocities()[1].x > 0.0);
    }

    // --- zero and one particle ---

    #[test]
    fn zero_particles_step_without_panicking() {
        let mut sim = Simulation::new(
            world(),
            one_colour(0.5, Params::default()),
            Particles::default(),
            DT,
        )
        .unwrap();
        for _ in 0..10 {
            sim.step();
        }
        assert_eq!(sim.particles().len(), 0);
        assert!(sim.particles().is_empty());
        assert_eq!(sim.step_count(), 10);
    }

    #[test]
    fn one_particle_at_rest_stays_put() {
        let particles = at_rest(vec![Vec2::new(30.0, 40.0)], vec![0]);
        let mut sim =
            Simulation::new(world(), one_colour(1.0, Params::default()), particles, DT).unwrap();
        for _ in 0..10 {
            sim.step();
        }
        assert_eq!(sim.particles().positions(), &[Vec2::new(30.0, 40.0)]);
        assert_eq!(sim.particles().velocities(), &[Vec2::ZERO]);
        assert_eq!(sim.step_count(), 10);
    }

    #[test]
    fn one_moving_particle_damps_and_drifts() {
        let start = Vec2::new(30.0, 40.0);
        let v0 = Vec2::new(30.0, -40.0);
        let friction = 2.0_f32;
        let particles = Particles::new(vec![start], vec![v0], vec![0]).unwrap();
        let mut sim =
            Simulation::new(world(), one_colour(1.0, Params::default()), particles, DT).unwrap();
        sim.step();

        let damp = (-friction * DT).exp();
        let v = sim.particles().velocities()[0];
        assert_close(v.x, v0.x * damp, 1e-6);
        assert_close(v.y, v0.y * damp, 1e-6);
        assert!(v.x < v0.x && v.y > v0.y, "friction must slow the particle");

        let p = sim.particles().positions()[0];
        assert_close(p.x, start.x + v0.x * damp * DT, 1e-6);
        assert_close(p.y, start.y + v0.y * damp * DT, 1e-6);
    }

    #[test]
    fn one_fast_particle_is_capped_at_max_speed() {
        let particles =
            Particles::new(vec![Vec2::ZERO], vec![Vec2::new(3000.0, 4000.0)], vec![0]).unwrap();
        let mut sim =
            Simulation::new(world(), one_colour(0.0, frictionless()), particles, DT).unwrap();
        sim.step();
        let v = sim.particles().velocities()[0];
        assert_close(v.x, 120.0, 1e-6);
        assert_close(v.y, 160.0, 1e-6);
    }

    // --- wrapping ---

    #[test]
    fn particle_moves_across_edge() {
        // Speed 4 for dt 0.5 with no friction is a displacement of exactly 2.
        let particles = Particles::new(
            vec![Vec2::new(99.0, 50.0)],
            vec![Vec2::new(4.0, 0.0)],
            vec![0],
        )
        .unwrap();
        let mut sim =
            Simulation::new(world(), one_colour(0.0, frictionless()), particles, 0.5).unwrap();
        sim.step();
        assert_eq!(sim.particles().positions(), &[Vec2::new(1.0, 50.0)]);
        assert_eq!(sim.particles().velocities(), &[Vec2::new(4.0, 0.0)]);
    }

    #[test]
    fn particle_moves_across_the_left_and_bottom_edges() {
        let particles = Particles::new(
            vec![Vec2::new(1.0, 0.5)],
            vec![Vec2::new(-4.0, -3.0)],
            vec![0],
        )
        .unwrap();
        let mut sim =
            Simulation::new(world(), one_colour(0.0, frictionless()), particles, 0.5).unwrap();
        sim.step();
        assert_eq!(sim.particles().positions(), &[Vec2::new(99.0, 99.0)]);
    }

    #[test]
    fn particles_interact_across_edge() {
        // 2 apart through the seam, which is exactly r_peak, so the force is the full weight.
        let particles = at_rest(
            vec![Vec2::new(1.0, 50.0), Vec2::new(99.0, 50.0)],
            vec![0, 0],
        );
        let mut sim =
            Simulation::new(world(), one_colour(1.0, short_range()), particles, DT).unwrap();
        sim.step();

        let v = sim.particles().velocities();
        // Force 1, strength 100, no friction: each gains 100 * dt toward the other.
        assert_close(v[0].x, -100.0 * DT, 1e-6);
        assert_close(v[1].x, 100.0 * DT, 1e-6);
        assert_eq!(v[0].y, 0.0);
        assert_eq!(v[1].y, 0.0);

        // They moved toward the seam, not toward the middle of the world.
        let p = sim.particles().positions();
        assert!(p[0].x < 1.0 && p[0].x > 0.9, "x = {}", p[0].x);
        assert!(p[1].x > 99.0 && p[1].x < 99.1, "x = {}", p[1].x);
    }

    #[test]
    fn particles_repel_across_edge_inside_r_repel() {
        // Default radii: 2 apart is deep inside r_repel, so even a full positive weight repels.
        let particles = at_rest(
            vec![Vec2::new(1.0, 50.0), Vec2::new(99.0, 50.0)],
            vec![0, 0],
        );
        let mut sim =
            Simulation::new(world(), one_colour(1.0, frictionless()), particles, DT).unwrap();
        sim.step();
        let v = sim.particles().velocities();
        let expected = (1.0 - 2.0 / 25.0) * 100.0 * DT;
        assert_close(v[0].x, expected, 1e-5);
        assert_close(v[1].x, -expected, 1e-5);
    }

    // --- force accumulation ---

    #[test]
    fn particles_beyond_r_attract_do_not_interact() {
        let particles = at_rest(
            vec![Vec2::new(10.0, 50.0), Vec2::new(30.0, 50.0)],
            vec![0, 0],
        );
        let mut sim =
            Simulation::new(world(), one_colour(1.0, short_range()), particles, DT).unwrap();
        sim.step();
        assert_eq!(sim.particles().velocities(), &[Vec2::ZERO, Vec2::ZERO]);
        assert_eq!(
            sim.particles().positions(),
            &[Vec2::new(10.0, 50.0), Vec2::new(30.0, 50.0)]
        );
    }

    #[test]
    fn symmetric_pair_gets_exactly_opposite_velocities() {
        // Both forces come from the old positions. Updating particle 0 before computing
        // particle 1 would break this exact symmetry.
        let particles = at_rest(
            vec![Vec2::new(40.0, 47.0), Vec2::new(43.0, 51.0)],
            vec![0, 0],
        );
        let mut sim =
            Simulation::new(world(), one_colour(0.7, short_range()), particles, DT).unwrap();
        for _ in 0..20 {
            sim.step();
            let v = sim.particles().velocities();
            assert_eq!(v[0].x, -v[1].x);
            assert_eq!(v[0].y, -v[1].y);
            assert!(v[0].x != 0.0 && v[0].y != 0.0);
        }
    }

    #[test]
    fn weight_is_the_force_on_the_subject_from_the_other() {
        // weight(0, 1) = 1: colour 0 is attracted to colour 1.
        // weight(1, 0) = -1: colour 1 is repelled by colour 0. So both move in +x: a chase.
        let rules = RuleSet::new(2, vec![0.0, 1.0, -1.0, 0.0], short_range()).unwrap();
        let particles = at_rest(
            vec![Vec2::new(40.0, 50.0), Vec2::new(42.0, 50.0)],
            vec![0, 1],
        );
        let mut sim = Simulation::new(world(), rules, particles, DT).unwrap();
        sim.step();
        let v = sim.particles().velocities();
        assert_close(v[0].x, 100.0 * DT, 1e-6);
        assert_close(v[1].x, 100.0 * DT, 1e-6);
    }

    #[test]
    fn coincident_pair_exerts_no_force() {
        let particles = at_rest(vec![Vec2::new(40.0, 50.0); 2], vec![0, 0]);
        let mut sim =
            Simulation::new(world(), one_colour(1.0, Params::default()), particles, DT).unwrap();
        sim.step();
        assert_eq!(sim.particles().velocities(), &[Vec2::ZERO, Vec2::ZERO]);
    }

    #[test]
    fn forces_from_several_neighbours_add_up() {
        // The middle particle has equal neighbours on both sides, so it feels nothing. Each
        // outer particle is pulled inward twice: by the middle one at distance 2 (r_peak) and
        // by the far one at distance 4 (on the falling segment).
        let particles = at_rest(
            vec![
                Vec2::new(48.0, 50.0),
                Vec2::new(50.0, 50.0),
                Vec2::new(52.0, 50.0),
            ],
            vec![0, 0, 0],
        );
        let mut sim =
            Simulation::new(world(), one_colour(1.0, short_range()), particles, DT).unwrap();
        sim.step();
        let v = sim.particles().velocities();
        // Force from the neighbour at 2 is 1; from the one at 4 it is (10 - 4) / (10 - 2).
        let expected = (1.0 + 0.75) * 100.0 * DT;
        assert_close(v[0].x, expected, 1e-6);
        assert_eq!(v[1], Vec2::ZERO);
        assert_close(v[2].x, -expected, 1e-6);
    }

    // --- conversions: what only this module can see ---

    use crate::{Conversion, ConversionSet};

    /// Two colours without forces; colour 0 turns colour 1 into 0 inside a radius of 3.
    fn converting(probability: f32) -> RuleSet {
        let set = ConversionSet::new(
            3.0,
            vec![Conversion {
                by: 0,
                from: 1,
                to: 0,
                probability,
                gain: 0.0,
            }],
        )
        .unwrap();
        RuleSet::new(2, vec![0.0; 4], short_range())
            .unwrap()
            .with_conversions(Some(set))
            .unwrap()
    }

    #[test]
    fn the_draw_of_a_pair_is_chance_of_seed_step_before_target_and_converter() {
        // Particles 0 and 2 are far away and only shift the indices: the target is index 3
        // and its converter is index 1. Probability one half, so the outcome follows the draw.
        let positions = vec![
            Vec2::new(10.0, 10.0),
            Vec2::new(50.0, 50.0),
            Vec2::new(90.0, 10.0),
            Vec2::new(52.0, 50.0),
        ];
        let (mut converted, mut kept) = (0, 0);
        for chance_seed in 0..40 {
            let particles = at_rest(positions.clone(), vec![0, 0, 0, 1]);
            let mut sim = Simulation::new(world(), converting(0.5), particles, DT)
                .unwrap()
                .with_chance_seed(chance_seed);
            // Until it converts, each step is a fresh draw at the step count before the step.
            for step in 0..20_u64 {
                let expected = chance(chance_seed, step, 3, 1) < 0.5;
                sim.step();
                let now = sim.particles().colours()[3];
                assert_eq!(
                    now == 0,
                    expected,
                    "chance seed {chance_seed}, step count {step} before the step"
                );
                if expected {
                    converted += 1;
                    break;
                }
                kept += 1;
            }
        }
        // Both outcomes occurred often, so neither branch of the comparison is idle.
        assert!(
            converted >= 30 && kept >= 20,
            "{converted} converted, {kept} kept"
        );
    }

    #[test]
    fn the_scratch_buffer_is_empty_between_steps() {
        let particles = || {
            at_rest(
                vec![Vec2::new(50.0, 50.0), Vec2::new(52.0, 50.0)],
                vec![0, 1],
            )
        };
        let mut sim = Simulation::new(world(), converting(1.0), particles(), DT).unwrap();
        sim.step();
        assert_eq!(sim.particles().colours(), &[0, 0]);
        assert!(sim.pending.is_empty());

        let plain = RuleSet::new(2, vec![0.0; 4], short_range()).unwrap();
        let mut sim = Simulation::new(world(), plain, particles(), DT).unwrap();
        for _ in 0..5 {
            sim.step();
            assert!(sim.pending.is_empty());
        }

        // A rule set whose rules never succeed leaves it empty too.
        let mut sim = Simulation::new(world(), converting(0.0), particles(), DT).unwrap();
        for _ in 0..5 {
            sim.step();
            assert!(sim.pending.is_empty());
        }
    }

    #[test]
    fn step_count_counts_steps() {
        let mut sim = Simulation::new(
            world(),
            one_colour(0.0, Params::default()),
            at_rest(vec![Vec2::ZERO], vec![0]),
            DT,
        )
        .unwrap();
        assert_eq!(sim.step_count(), 0);
        sim.step();
        assert_eq!(sim.step_count(), 1);
        for _ in 0..41 {
            sim.step();
        }
        assert_eq!(sim.step_count(), 42);
    }
}
