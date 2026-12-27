//! Owns the simulation inside the Bevy app and steps it at a fixed rate.
//!
//! Bevy's `FixedUpdate` decides how many steps run per frame; the core keeps its own `dt`, set
//! once at construction. No Bevy time value is passed into the core, so the state after N
//! steps does not depend on the frame rate.

use bevy::prelude::*;
use gameofme_app::camera::WorldSize;
use gameofme_sim::{Params, Particles, Rng, RuleSet, SimError, Simulation, World as SimWorld};

/// What the app needs to know to build a simulation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimConfig {
    pub world_width: f32,
    pub world_height: f32,
    pub particles: usize,
    pub colours: usize,
    pub steps_per_second: f64,
}

impl Default for SimConfig {
    fn default() -> Self {
        SimConfig {
            world_width: 1600.0,
            world_height: 900.0,
            particles: 1000,
            colours: 6,
            steps_per_second: 60.0,
        }
    }
}

/// Upper bound on simulation steps in one frame. A frame slower than this many timesteps
/// makes the simulation run in slow motion instead of trying to catch up.
pub const MAX_STEPS_PER_FRAME: u32 = 2;

/// Builds a simulation from a config and a seed.
///
/// Rules are drawn before the spawn, so the rule set for a seed does not depend on the
/// particle count.
///
/// The chance seed is `seed`, as [`Simulation::from_seed`] sets it. Random rules have no
/// conversions, so it decides nothing here; it is set so that no simulation the app builds
/// is left on the core's default of 0, whatever rules are swapped into it later.
pub fn build_simulation(config: &SimConfig, seed: u64) -> Result<Simulation, SimError> {
    let world = SimWorld::new(config.world_width, config.world_height)?;
    let mut rng = Rng::new(seed);
    let rules = RuleSet::random(config.colours, Params::default(), &mut rng)?;
    let particles = Particles::spawn_uniform(&world, config.particles, config.colours, &mut rng)?;
    let dt = (1.0 / config.steps_per_second) as f32;
    Ok(Simulation::new(world, rules, particles, dt)?.with_chance_seed(seed))
}

/// Builds a simulation that runs the given rules, from a config and a seed.
///
/// The colour count is the rule set's; `config.colours` is ignored. The seed places the
/// particles and is the chance seed of the conversions, both through
/// [`Simulation::from_seed`]. For one seed the spawn differs from [`build_simulation`]'s,
/// which draws its random rules from the same generator first.
pub fn build_simulation_with_rules(
    config: &SimConfig,
    seed: u64,
    rules: &RuleSet,
) -> Result<Simulation, SimError> {
    let world = SimWorld::new(config.world_width, config.world_height)?;
    Simulation::from_seed(
        world,
        rules.clone(),
        config.particles,
        (1.0 / config.steps_per_second) as f32,
        seed,
    )
}

/// Picks the builder: the given rules when there are some, random rules from the seed
/// otherwise.
fn build_for(
    config: &SimConfig,
    seed: u64,
    rules: Option<&RuleSet>,
) -> Result<Simulation, SimError> {
    match rules {
        Some(rules) => build_simulation_with_rules(config, seed, rules),
        None => build_simulation(config, seed),
    }
}

/// The running simulation, with the seed, the config and the rules it was built from.
#[derive(Resource)]
pub struct SimState {
    pub sim: Simulation,
    pub seed: u64,
    pub config: SimConfig,
    /// Pinned rules, kept across restarts; `None` draws random rules per seed.
    pub rules: Option<RuleSet>,
    /// While true, `FixedUpdate` does not step.
    pub paused: bool,
    /// Goes up by one each time `sim` is replaced.
    pub generation: u64,
}

/// The only places the app replaces the simulation or its rules. On any `Err` they leave
/// `self` exactly as it was. While `rules` is `Some`, it equals `sim.rules()`.
impl SimState {
    /// Live edit: swaps the rules in the running simulation, then pins them. The particles
    /// and the step count stay.
    ///
    /// The core refuses with `ColourOutOfRange` when a particle's colour is not below the
    /// new colour count.
    pub fn tweak_rules(&mut self, rules: RuleSet) -> Result<(), SimError> {
        self.sim.set_rules(rules.clone())?;
        self.rules = Some(rules);
        Ok(())
    }

    /// Wholesale replacement: rebuilds from the current seed at step 0 and pins the rules.
    pub fn replace_rules(&mut self, rules: RuleSet) -> Result<(), SimError> {
        self.sim = build_simulation_with_rules(&self.config, self.seed, &rules)?;
        self.rules = Some(rules);
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// Rebuilds for `seed` with the pinned rules, or random rules when none are pinned.
    pub fn restart(&mut self, seed: u64) -> Result<(), SimError> {
        self.sim = build_for(&self.config, seed, self.rules.as_ref())?;
        self.seed = seed;
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }
}

/// The `Update` systems that may replace the simulation, its rules or its run state. Systems
/// that read the simulation to draw it are ordered after this set, so the frame that handles
/// a key already shows its effect.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SimWrites;

/// Inserts [`SimState`] and steps it in `FixedUpdate`.
pub struct SimPlugin {
    pub config: SimConfig,
    pub seed: u64,
    /// Rules to run instead of the random ones drawn from the seed.
    pub rules: Option<RuleSet>,
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        let sim = build_for(&self.config, self.seed, self.rules.as_ref())
            .expect("the simulation config given to SimPlugin must be valid");
        let world_size = Vec2::new(sim.world().width(), sim.world().height());
        app.insert_resource(WorldSize(world_size));
        app.insert_resource(SimState {
            sim,
            seed: self.seed,
            config: self.config,
            rules: self.rules.clone(),
            paused: false,
            generation: 0,
        })
        .add_systems(Startup, configure_time)
        .add_systems(FixedUpdate, step_simulation)
        .add_systems(Update, restart_on_key.in_set(SimWrites));
    }
}

fn configure_time(
    state: Res<SimState>,
    mut fixed: ResMut<Time<Fixed>>,
    mut virt: ResMut<Time<Virtual>>,
) {
    fixed.set_timestep_hz(state.config.steps_per_second);
    virt.set_max_delta(fixed.timestep() * MAX_STEPS_PER_FRAME);
}

/// One step per fixed timestep, none while paused. `FixedUpdate` itself keeps running during
/// a pause, so no time piles up to be stepped in a burst on resume.
fn step_simulation(mut state: ResMut<SimState>) {
    if state.paused {
        return;
    }
    state.sim.step();
}

/// The run-control keys: `R` restarts with the next seed and `Shift+R` with the same one,
/// both keeping pinned rules; `Space` pauses and resumes; `.` takes one step while paused.
pub(crate) fn restart_on_key(keys: Res<ButtonInput<KeyCode>>, mut state: ResMut<SimState>) {
    if keys.just_pressed(KeyCode::KeyR) {
        let seed = if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
            state.seed
        } else {
            state.seed.wrapping_add(1)
        };
        // The config already built once, so an error is not expected; `restart` then keeps
        // the running simulation.
        if let Err(err) = state.restart(seed) {
            error!("restart with seed {seed} failed: {err:?}");
        }
    }
    if keys.just_pressed(KeyCode::Space) {
        state.paused = !state.paused;
    }
    if keys.just_pressed(KeyCode::Period) && state.paused {
        state.sim.step();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;

    fn small() -> SimConfig {
        SimConfig {
            particles: 50,
            ..SimConfig::default()
        }
    }

    fn headless() -> App {
        headless_with_config(small())
    }

    fn headless_with_config(config: SimConfig) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins(SimPlugin {
                config,
                seed: 7,
                rules: None,
            });
        app
    }

    /// Three colours, each drawn to the next: an asymmetric matrix no seed would draw.
    fn three_colours() -> RuleSet {
        RuleSet::new(
            3,
            vec![0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4],
            Params::default(),
        )
        .unwrap()
    }

    fn headless_with_rules(rules: RuleSet) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins(SimPlugin {
                config: small(),
                seed: 7,
                rules: Some(rules),
            });
        app
    }

    fn steps(app: &App) -> u64 {
        app.world().resource::<SimState>().sim.step_count()
    }

    #[test]
    fn the_camera_is_given_the_size_of_the_world() {
        // The default world, and one that differs from it in both directions.
        for (world_width, world_height) in [(1600.0, 900.0), (700.0, 1100.0)] {
            let mut app = headless_with_config(SimConfig {
                world_width,
                world_height,
                ..small()
            });
            let size = *app.world().resource::<WorldSize>();
            assert_eq!(size, WorldSize(Vec2::new(world_width, world_height)));
            app.world_mut()
                .resource_mut::<SimState>()
                .restart(8)
                .unwrap();
            app.update();
            assert_eq!(*app.world().resource::<WorldSize>(), size);
        }
    }

    #[test]
    fn default_config_has_the_designed_values() {
        let config = SimConfig::default();
        assert_eq!(config.world_width, 1600.0);
        assert_eq!(config.world_height, 900.0);
        assert_eq!(config.particles, 1000);
        assert_eq!(config.colours, 6);
        assert_eq!(config.steps_per_second, 60.0);
    }

    #[test]
    fn same_seed_builds_the_same_simulation() {
        let a = build_simulation(&small(), 11).unwrap();
        let b = build_simulation(&small(), 11).unwrap();
        assert_eq!(a.particles(), b.particles());
        assert_eq!(a.rules().matrix(), b.rules().matrix());
        assert_eq!(a.particles().len(), 50);
        assert_eq!(a.rules().colours(), 6);
        assert_eq!(a.world().width(), 1600.0);
        assert_eq!(a.world().height(), 900.0);
    }

    #[test]
    fn different_seed_builds_a_different_simulation() {
        let a = build_simulation(&small(), 11).unwrap();
        let b = build_simulation(&small(), 12).unwrap();
        assert_ne!(a.particles(), b.particles());
        assert_ne!(a.rules().matrix(), b.rules().matrix());
    }

    #[test]
    fn rules_do_not_depend_on_particle_count() {
        let few = build_simulation(&small(), 3).unwrap();
        let many = build_simulation(
            &SimConfig {
                particles: 200,
                ..small()
            },
            3,
        )
        .unwrap();
        assert_eq!(few.particles().len(), 50);
        assert_eq!(many.particles().len(), 200);
        assert_eq!(few.rules().matrix(), many.rules().matrix());
    }

    #[test]
    fn dt_is_the_reciprocal_of_the_step_rate() {
        let sim = build_simulation(&small(), 1).unwrap();
        assert_eq!(sim.dt(), (1.0_f64 / 60.0) as f32);
        assert_eq!(sim.dt(), 1.0_f32 / 60.0);
    }

    #[test]
    fn invalid_config_is_an_error() {
        let config = SimConfig {
            colours: 0,
            ..small()
        };
        assert!(build_simulation(&config, 1).is_err());
    }

    #[test]
    fn one_step_per_update_at_the_fixed_rate() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.update();
        assert_eq!(steps(&app), 0, "the first update has no elapsed time");
        for expected in 1..=10 {
            app.update();
            assert_eq!(steps(&app), expected);
        }
    }

    #[test]
    fn step_rate_is_independent_of_frame_rate() {
        let mut app = headless();
        app.update();
        let timestep = app.world().resource::<Time<Fixed>>().timestep();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(timestep / 2));
        let before = steps(&app);
        for _ in 0..120 {
            app.update();
        }
        // 120 half-timestep frames are 60 timesteps; nanosecond rounding of the halved
        // duration can leave the last one just short.
        let taken = steps(&app) - before;
        assert!((59..=60).contains(&taken), "took {taken} steps");
    }

    #[test]
    fn slow_frames_are_capped_at_two_steps() {
        let mut app = headless();
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(1)));
        let mut previous = steps(&app);
        for _ in 0..6 {
            app.update();
            let now = steps(&app);
            assert_eq!(now - previous, u64::from(MAX_STEPS_PER_FRAME));
            previous = now;
        }
    }

    #[test]
    fn time_is_configured_from_the_step_rate() {
        let mut app = headless();
        app.update();
        let timestep = app.world().resource::<Time<Fixed>>().timestep();
        let max_delta = app.world().resource::<Time<Virtual>>().max_delta();
        assert_eq!(timestep, Duration::from_secs_f64(1.0 / 60.0));
        assert_eq!(max_delta, timestep * 2);
    }

    #[test]
    fn r_restarts_with_the_next_seed() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(steps(&app), 3);
        let moved = app.world().resource::<SimState>().sim.particles().clone();

        // Stop time so the restarted simulation is observed before it steps.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyR);
        app.update();

        let state = app.world().resource::<SimState>();
        assert_eq!(state.seed, 8);
        assert_eq!(state.sim.step_count(), 0);
        assert_ne!(state.sim.particles(), &moved);
        let fresh = build_simulation(&small(), 8).unwrap();
        assert_eq!(state.sim.particles(), fresh.particles());
        assert_eq!(state.sim.rules().matrix(), fresh.rules().matrix());
    }

    #[test]
    fn other_keys_do_not_restart() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyF);
        app.update();
        assert_eq!(app.world().resource::<SimState>().seed, 7);
        assert_eq!(steps(&app), 2);
    }

    #[test]
    fn holding_r_restarts_once() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.update();
        app.update();

        // The frame the key goes down. Bevy's input system then clears the just-pressed
        // state at the start of every later frame while the key stays held.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyR);
        app.update();
        assert_eq!(app.world().resource::<SimState>().seed, 8);
        for _ in 0..5 {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            assert!(keys.pressed(KeyCode::KeyR));
            app.update();
        }

        let state = app.world().resource::<SimState>();
        assert_eq!(state.seed, 8, "one press is one restart");
        assert_eq!(
            state.sim.step_count(),
            5,
            "the restarted simulation keeps running"
        );
    }

    #[test]
    fn default_simulation_matches_an_all_pairs_twin() {
        use gameofme_sim::{AllPairs, SpatialGrid};

        // The app's simulation uses the spatial grid. Its state after every step is the same
        // as an all-pairs simulation's, so the picture for a seed is unchanged by the grid.
        // The annotations fail to compile if either side stops being what it claims.
        let mut sim: Simulation<SpatialGrid> = build_simulation(&SimConfig::default(), 1).unwrap();
        let mut twin: Simulation<AllPairs> = Simulation::with_search(
            *sim.world(),
            sim.rules().clone(),
            sim.particles().clone(),
            sim.dt(),
            AllPairs::default(),
        )
        .unwrap();
        assert_eq!(sim.particles().len(), 1000);
        let start = sim.particles().clone();
        for step in 1..=120 {
            sim.step();
            twin.step();
            assert_eq!(sim.particles(), twin.particles(), "step {step}");
        }
        assert_eq!(sim.step_count(), 120);
        assert_ne!(sim.particles(), &start, "the simulation did not move");
    }

    #[test]
    fn given_rules_set_the_colour_count_and_the_matrix() {
        let rules = three_colours();
        // `config.colours` stays 6 and is ignored.
        let sim = build_simulation_with_rules(&small(), 11, &rules).unwrap();
        assert_eq!(small().colours, 6);
        assert_eq!(sim.rules(), &rules);
        assert_eq!(sim.rules().colours(), 3);
        assert_eq!(
            sim.rules().matrix(),
            &[0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4]
        );
        assert_eq!(sim.particles().len(), 50);
        assert_eq!(sim.step_count(), 0);
        assert!(sim.particles().colours().iter().all(|&colour| colour < 3));
        for colour in 0..3 {
            assert!(
                sim.particles().colours().contains(&colour),
                "no particle of colour {colour}"
            );
        }
    }

    #[test]
    fn given_rules_build_what_from_seed_builds() {
        let rules = three_colours();
        for seed in [0, 1, 42, u64::MAX] {
            let mut built = build_simulation_with_rules(&small(), seed, &rules).unwrap();
            let mut direct = Simulation::from_seed(
                SimWorld::new(1600.0, 900.0).unwrap(),
                rules.clone(),
                50,
                1.0_f32 / 60.0,
                seed,
            )
            .unwrap();
            assert_eq!(built.world(), direct.world());
            assert_eq!(built.rules(), direct.rules());
            assert_eq!(built.dt().to_bits(), direct.dt().to_bits());
            assert_eq!(built.particles(), direct.particles(), "seed {seed}, spawn");
            for _ in 0..30 {
                built.step();
                direct.step();
            }
            assert_eq!(
                built.particles(),
                direct.particles(),
                "seed {seed}, step 30"
            );
        }
    }

    #[test]
    fn given_rules_are_the_same_for_every_seed_but_the_spawn_is_not() {
        let rules = three_colours();
        let a = build_simulation_with_rules(&small(), 11, &rules).unwrap();
        let b = build_simulation_with_rules(&small(), 11, &rules).unwrap();
        let c = build_simulation_with_rules(&small(), 12, &rules).unwrap();
        assert_eq!(a.particles(), b.particles());
        assert_eq!(a.rules(), c.rules());
        assert_ne!(a.particles(), c.particles());
    }

    #[test]
    fn given_rules_with_an_invalid_config_are_an_error() {
        let rules = three_colours();
        let no_width = SimConfig {
            world_width: 0.0,
            ..small()
        };
        assert!(build_simulation_with_rules(&no_width, 1, &rules).is_err());
        let no_rate = SimConfig {
            steps_per_second: 0.0,
            ..small()
        };
        assert!(build_simulation_with_rules(&no_rate, 1, &rules).is_err());
        // A colour count of zero in the config does not matter: the rules carry their own.
        let no_colours = SimConfig {
            colours: 0,
            ..small()
        };
        assert!(build_simulation_with_rules(&no_colours, 1, &rules).is_ok());
    }

    #[test]
    fn plugin_without_rules_builds_the_random_simulation() {
        let app = headless();
        let state = app.world().resource::<SimState>();
        let fresh = build_simulation(&small(), 7).unwrap();
        assert!(state.rules.is_none());
        assert_eq!(state.sim.particles(), fresh.particles());
        assert_eq!(state.sim.rules(), fresh.rules());
    }

    #[test]
    fn plugin_with_rules_builds_from_them() {
        let rules = three_colours();
        let app = headless_with_rules(rules.clone());
        let state = app.world().resource::<SimState>();
        let fresh = build_simulation_with_rules(&small(), 7, &rules).unwrap();
        assert_eq!(state.seed, 7);
        assert_eq!(state.rules.as_ref(), Some(&rules));
        assert_eq!(state.sim.rules(), &rules);
        assert_eq!(state.sim.particles(), fresh.particles());
    }

    #[test]
    fn r_keeps_the_given_rules_and_advances_the_seed() {
        let rules = three_colours();
        let mut app = headless_with_rules(rules.clone());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(steps(&app), 3);

        // Stop time so the restarted simulation is observed before it steps.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        for expected_seed in [8, 9] {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(KeyCode::KeyR);
            keys.clear();
            keys.press(KeyCode::KeyR);
            app.update();

            let state = app.world().resource::<SimState>();
            assert_eq!(state.seed, expected_seed);
            assert_eq!(state.rules.as_ref(), Some(&rules));
            assert_eq!(state.sim.step_count(), 0);
            assert_eq!(state.sim.rules(), &rules);
            let fresh = build_simulation_with_rules(&small(), expected_seed, &rules).unwrap();
            assert_eq!(state.sim.particles(), fresh.particles());
            let random = build_simulation(&small(), expected_seed).unwrap();
            assert_ne!(state.sim.rules().matrix(), random.rules().matrix());
        }
    }

    // --- run control ---

    /// Presses the keys for one frame, the way Bevy's input system would report a tap.
    fn tap(app: &mut App, pressed: &[KeyCode]) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        for &key in pressed {
            keys.press(key);
        }
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        for &key in pressed {
            keys.release(key);
        }
        keys.clear();
    }

    fn state(app: &App) -> &SimState {
        app.world().resource::<SimState>()
    }

    /// The invariant of the write contract: pinned rules are the rules in force.
    fn assert_pinned_rules_are_in_force(app: &App) {
        let state = state(app);
        if let Some(pinned) = &state.rules {
            assert_eq!(pinned, state.sim.rules());
        }
    }

    /// Three colours with other weights and another friction than [`three_colours`].
    fn other_three_colours() -> RuleSet {
        RuleSet::new(
            3,
            vec![-0.25, 0.5, 0.0, 1.0, -1.0, 0.125, 0.0, 0.75, -0.5],
            Params {
                friction: 1.5,
                ..Params::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn a_new_state_is_running_at_generation_zero() {
        for app in [headless(), headless_with_rules(three_colours())] {
            assert!(!state(&app).paused);
            assert_eq!(state(&app).generation, 0);
            assert_pinned_rules_are_in_force(&app);
        }
    }

    #[test]
    fn space_pauses_and_resuming_takes_one_step_per_update() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(steps(&app), 3);

        // The key is read in `Update`, after this frame's fixed step.
        tap(&mut app, &[KeyCode::Space]);
        assert!(state(&app).paused);
        assert_eq!(steps(&app), 4);
        let frozen = state(&app).sim.particles().clone();
        for _ in 0..10 {
            app.update();
            assert_eq!(steps(&app), 4);
        }
        assert_eq!(state(&app).sim.particles(), &frozen);
        assert_eq!(state(&app).generation, 0);

        // Resume: the frame of the key press is still paused when its fixed step runs.
        tap(&mut app, &[KeyCode::Space]);
        assert!(!state(&app).paused);
        assert_eq!(steps(&app), 4);
        for expected in 5..=14 {
            app.update();
            assert_eq!(steps(&app), expected, "no burst after the pause");
        }
    }

    #[test]
    fn a_long_pause_in_slow_frames_leaves_no_backlog() {
        let mut app = headless();
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(1)));
        app.world_mut().resource_mut::<SimState>().paused = true;
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(steps(&app), 0);
        app.world_mut().resource_mut::<SimState>().paused = false;
        // Ten paused seconds are not owed: a resumed frame takes what any slow frame takes.
        app.update();
        assert_eq!(steps(&app), u64::from(MAX_STEPS_PER_FRAME));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.update();
        assert_eq!(steps(&app), u64::from(MAX_STEPS_PER_FRAME));
    }

    #[test]
    fn holding_space_toggles_once() {
        let mut app = headless();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        for _ in 0..5 {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            assert!(keys.pressed(KeyCode::Space));
            app.update();
            assert!(state(&app).paused);
        }
    }

    #[test]
    fn period_takes_one_step_when_paused_and_none_when_running() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(steps(&app), 3);

        // Running, with time stopped so the fixed schedule adds nothing: the key does nothing.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        tap(&mut app, &[KeyCode::Period]);
        assert_eq!(steps(&app), 3);

        // Running at the fixed rate: the frame takes its one step and no second one.
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        tap(&mut app, &[KeyCode::Period]);
        assert_eq!(steps(&app), 4);

        tap(&mut app, &[KeyCode::Space]);
        assert!(state(&app).paused);
        assert_eq!(steps(&app), 5);

        // Paused: each press is one step of the core, the same step an unpaused run takes.
        let mut twin = build_simulation(&small(), 7).unwrap();
        for _ in 0..5 {
            twin.step();
        }
        for expected in 6..=8 {
            tap(&mut app, &[KeyCode::Period]);
            twin.step();
            assert_eq!(steps(&app), expected);
            assert_eq!(state(&app).sim.particles(), twin.particles());
            app.update();
            assert_eq!(steps(&app), expected, "no step without a press");
        }
        assert!(state(&app).paused);
        assert_eq!(state(&app).generation, 0);

        // Holding the key is one step.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Period);
        app.update();
        for _ in 0..5 {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .clear();
            app.update();
        }
        assert_eq!(steps(&app), 9);
    }

    #[test]
    fn shift_r_restarts_with_the_same_seed() {
        for shift in [KeyCode::ShiftLeft, KeyCode::ShiftRight] {
            let mut app = headless();
            app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
            for _ in 0..4 {
                app.update();
            }
            assert_eq!(steps(&app), 3);
            let fresh = build_simulation(&small(), 7).unwrap();
            assert_ne!(state(&app).sim.particles(), fresh.particles());

            // Stop time so the restarted simulation is observed before it steps.
            app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
            tap(&mut app, &[shift, KeyCode::KeyR]);

            let state = state(&app);
            assert_eq!(state.seed, 7);
            assert_eq!(state.generation, 1);
            assert_eq!(state.sim.step_count(), 0);
            assert_eq!(state.sim.particles(), fresh.particles());
            assert_eq!(state.sim.rules(), fresh.rules());
            assert!(state.rules.is_none(), "a restart pins nothing");
            assert!(!state.paused);
        }
    }

    #[test]
    fn shift_r_keeps_pinned_rules_and_the_pause() {
        let rules = three_colours();
        let mut app = headless_with_rules(rules.clone());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        tap(&mut app, &[KeyCode::Space]);
        assert_eq!(steps(&app), 4);
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);

        let fresh = build_simulation_with_rules(&small(), 7, &rules).unwrap();
        let state = state(&app);
        assert_eq!(state.seed, 7);
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.particles(), fresh.particles());
        assert_eq!(state.rules.as_ref(), Some(&rules));
        assert!(state.paused, "a restart does not resume");
        assert_pinned_rules_are_in_force(&app);
    }

    #[test]
    fn shift_alone_does_nothing() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.update();
        app.update();
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        assert_eq!(state(&app).seed, 7);
        assert_eq!(state(&app).generation, 0);
        assert!(!state(&app).paused);
        assert_eq!(steps(&app), 2);
    }

    #[test]
    fn generation_rises_when_the_simulation_is_replaced_and_not_on_a_tweak() {
        let mut app = headless_with_rules(three_colours());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.update();
        app.update();
        assert_eq!(state(&app).generation, 0, "stepping is not a replacement");

        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).generation, 1);
        assert_eq!(state(&app).seed, 8);
        assert_pinned_rules_are_in_force(&app);

        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
        assert_eq!(state(&app).generation, 2);
        assert_eq!(state(&app).seed, 8);
        assert_pinned_rules_are_in_force(&app);

        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.replace_rules(other_three_colours()), Ok(()));
        assert_eq!(state_mut.generation, 3);
        assert_pinned_rules_are_in_force(&app);

        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.tweak_rules(three_colours()), Ok(()));
        assert_eq!(state_mut.generation, 3);
        assert_pinned_rules_are_in_force(&app);

        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.restart(20), Ok(()));
        assert_eq!(state_mut.generation, 4);
        assert_eq!(state_mut.seed, 20);
        assert_pinned_rules_are_in_force(&app);

        tap(&mut app, &[KeyCode::Space]);
        tap(&mut app, &[KeyCode::Period]);
        assert_eq!(state(&app).generation, 4, "pause and step replace nothing");
    }

    #[test]
    fn tweak_rules_keeps_the_particles_and_the_step_count_and_pins_the_rules() {
        let mut app = headless_with_rules(three_colours());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..6 {
            app.update();
        }
        assert_eq!(steps(&app), 5);
        let before = state(&app).sim.particles().clone();

        let new = other_three_colours();
        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.tweak_rules(new.clone()), Ok(()));

        let state = state(&app);
        assert_eq!(state.sim.particles(), &before);
        assert_eq!(state.sim.step_count(), 5);
        assert_eq!(state.sim.rules(), &new);
        assert_eq!(state.rules.as_ref(), Some(&new));
        assert_eq!(state.seed, 7);
        assert_eq!(state.generation, 0);
        assert_pinned_rules_are_in_force(&app);

        // The next step uses the new rules: it is the step a twin with those rules takes.
        let mut twin = Simulation::new(
            SimWorld::new(1600.0, 900.0).unwrap(),
            new,
            before,
            1.0_f32 / 60.0,
        )
        .unwrap();
        twin.step();
        app.update();
        assert_eq!(steps(&app), 6);
        assert_eq!(
            app.world().resource::<SimState>().sim.particles(),
            twin.particles()
        );
    }

    #[test]
    fn tweak_rules_pins_rules_that_were_random() {
        let mut app = headless();
        let mut matrix = state(&app).sim.rules().matrix().to_vec();
        matrix[1] = if matrix[1] == 0.5 { -0.5 } else { 0.5 };
        let new = RuleSet::new(6, matrix, Params::default()).unwrap();
        assert!(state(&app).rules.is_none());

        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.tweak_rules(new.clone()), Ok(()));
        assert_eq!(state(&app).rules.as_ref(), Some(&new));
        assert_pinned_rules_are_in_force(&app);

        // Pinned now: `R` keeps them instead of drawing the next seed's random rules.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        tap(&mut app, &[KeyCode::KeyR]);
        let state = state(&app);
        assert_eq!(state.seed, 8);
        assert_eq!(state.sim.rules(), &new);
        let fresh = build_simulation_with_rules(&small(), 8, &new).unwrap();
        assert_eq!(state.sim.particles(), fresh.particles());
        assert_pinned_rules_are_in_force(&app);
    }

    #[test]
    fn tweak_rules_with_too_few_colours_is_refused_and_changes_nothing() {
        // Unpinned (six random colours) and pinned (six colours from a rule set).
        let six = build_simulation(&small(), 3).unwrap().rules().clone();
        for mut app in [headless(), headless_with_rules(six)] {
            app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
            for _ in 0..4 {
                app.update();
            }
            let particles = state(&app).sim.particles().clone();
            let rules = state(&app).sim.rules().clone();
            let pinned = state(&app).rules.clone();
            assert!(particles.colours().iter().any(|&colour| colour >= 3));

            let mut state_mut = app.world_mut().resource_mut::<SimState>();
            assert_eq!(
                state_mut.tweak_rules(three_colours()),
                Err(SimError::ColourOutOfRange)
            );

            let state = state(&app);
            assert_eq!(state.sim.particles(), &particles);
            assert_eq!(state.sim.rules(), &rules);
            assert_eq!(state.rules, pinned);
            assert_eq!(state.sim.step_count(), 3);
            assert_eq!(state.seed, 7);
            assert_eq!(state.generation, 0);
            assert!(!state.paused);
            assert_pinned_rules_are_in_force(&app);
        }
    }

    #[test]
    fn replace_rules_rebuilds_from_the_current_seed_with_the_new_colour_count() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 8);
        app.update();
        assert_eq!(steps(&app), 1);

        let rules = three_colours();
        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.replace_rules(rules.clone()), Ok(()));

        let mut fresh = build_simulation_with_rules(&small(), 8, &rules).unwrap();
        let state = state(&app);
        assert_eq!(state.seed, 8);
        assert_eq!(state.generation, 2);
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.rules(), &rules);
        assert_eq!(state.rules.as_ref(), Some(&rules));
        assert_eq!(state.sim.particles().len(), 50);
        assert!(
            state
                .sim
                .particles()
                .colours()
                .iter()
                .all(|&colour| colour < 3)
        );
        assert_eq!(state.sim.particles(), fresh.particles());
        assert_eq!(state.sim.world(), fresh.world());
        assert_eq!(state.sim.dt().to_bits(), fresh.dt().to_bits());
        assert_pinned_rules_are_in_force(&app);

        // From here the run is the one `--rules` gives for this seed.
        for _ in 0..30 {
            app.update();
            fresh.step();
        }
        let state = app.world().resource::<SimState>();
        assert_eq!(state.sim.step_count(), 30);
        assert_eq!(state.sim.particles(), fresh.particles());
    }

    #[test]
    fn a_failed_replacement_or_restart_changes_nothing() {
        let mut app = headless_with_rules(three_colours());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..4 {
            app.update();
        }
        let particles = state(&app).sim.particles().clone();

        // A config that cannot build is not expected in the app; it is the way to an `Err`.
        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        state_mut.config.world_width = 0.0;
        assert!(state_mut.replace_rules(other_three_colours()).is_err());
        assert!(state_mut.restart(8).is_err());
        assert!(state_mut.restart(7).is_err());

        let state = state(&app);
        assert_eq!(state.sim.particles(), &particles);
        assert_eq!(state.sim.step_count(), 3);
        assert_eq!(state.sim.rules(), &three_colours());
        assert_eq!(state.rules.as_ref(), Some(&three_colours()));
        assert_eq!(state.seed, 7);
        assert_eq!(state.generation, 0);
        assert_pinned_rules_are_in_force(&app);

        // The keys report the failure and keep the simulation running.
        tap(&mut app, &[KeyCode::KeyR]);
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
        let state = app.world().resource::<SimState>();
        assert_eq!(state.seed, 7);
        assert_eq!(state.generation, 0);
        assert_eq!(state.sim.step_count(), 5);
    }

    // --- the chance seed (milestone 7) ---

    /// Six colours with random weights and certain conversions round a cycle of three.
    fn converting_six() -> RuleSet {
        use gameofme_sim::{Conversion, ConversionSet};

        let rule = |by, from, to| Conversion {
            by,
            from,
            to,
            probability: 0.5,
            gain: 0.0,
        };
        let conversions =
            ConversionSet::new(30.0, vec![rule(0, 1, 0), rule(1, 2, 1), rule(2, 0, 2)]).unwrap();
        RuleSet::random(6, Params::default(), &mut Rng::new(99))
            .unwrap()
            .with_conversions(Some(conversions))
            .unwrap()
    }

    /// Small and dense, so particles are in contact from the first step.
    fn dense() -> SimConfig {
        SimConfig {
            world_width: 300.0,
            world_height: 300.0,
            particles: 200,
            ..SimConfig::default()
        }
    }

    #[test]
    fn both_builders_set_the_chance_seed_to_the_seed() {
        for seed in [0, 1, 7, u64::MAX] {
            assert_eq!(
                build_simulation(&small(), seed).unwrap().chance_seed(),
                seed
            );
            let with_rules = build_simulation_with_rules(&small(), seed, &three_colours());
            assert_eq!(with_rules.unwrap().chance_seed(), seed);
        }
    }

    #[test]
    fn the_chance_seed_follows_the_seed_through_every_replacement() {
        let mut app = headless();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        assert_eq!(state(&app).sim.chance_seed(), 7);

        // Random rules, restarted by key.
        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 8);
        assert_eq!(state(&app).sim.chance_seed(), 8);
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
        assert_eq!(state(&app).sim.chance_seed(), 8);

        // A live edit keeps the simulation and so its chance seed.
        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.tweak_rules(converting_six()), Ok(()));
        assert_eq!(state_mut.sim.chance_seed(), 8);

        // Pinned rules, restarted and replaced.
        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 9);
        assert_eq!(state(&app).sim.chance_seed(), 9);
        let mut state_mut = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state_mut.replace_rules(three_colours()), Ok(()));
        assert_eq!(state_mut.sim.chance_seed(), 9);
        assert_eq!(state_mut.restart(20), Ok(()));
        assert_eq!(state_mut.sim.chance_seed(), 20);
    }

    #[test]
    fn converting_rules_swapped_into_a_random_rules_run_convert_by_the_run_s_seed() {
        // Random-rules mode is the one builder that does not go through `from_seed`. Rules
        // with conversions can only reach its simulation through `tweak_rules`; the draws
        // must then be the seed's, not those of the core's default chance seed of 0.
        let rules = converting_six();
        let config = dense();
        let colours_after = |seed: u64, chance_seed: Option<u64>| {
            let mut state = SimState {
                sim: build_simulation(&config, seed).unwrap(),
                seed,
                config,
                rules: None,
                paused: false,
                generation: 0,
            };
            if let Some(chance_seed) = chance_seed {
                state.sim = state.sim.with_chance_seed(chance_seed);
            }
            let spawned = state.sim.particles().colours().to_vec();
            state.tweak_rules(rules.clone()).unwrap();
            for _ in 0..20 {
                state.sim.step();
            }
            let after = state.sim.particles().colours().to_vec();
            assert_ne!(after, spawned, "nothing converted");
            after
        };
        let app = colours_after(5, None);
        assert_eq!(app, colours_after(5, None), "the same seed replays");
        assert_eq!(app, colours_after(5, Some(5)));
        assert_ne!(app, colours_after(5, Some(0)), "the chance seed is not 0");
        assert_ne!(app, colours_after(6, None));
    }
}
