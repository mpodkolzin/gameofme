//! Owns the simulation inside the Bevy app and steps it at a fixed rate.
//!
//! Bevy's `FixedUpdate` decides how many steps run per frame; the core keeps its own `dt`, set
//! once at construction. No Bevy time value is passed into the core, so the state after N
//! steps does not depend on the frame rate.

use bevy::prelude::*;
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
pub fn build_simulation(config: &SimConfig, seed: u64) -> Result<Simulation, SimError> {
    let world = SimWorld::new(config.world_width, config.world_height)?;
    let mut rng = Rng::new(seed);
    let rules = RuleSet::random(config.colours, Params::default(), &mut rng)?;
    let particles = Particles::spawn_uniform(&world, config.particles, config.colours, &mut rng)?;
    Simulation::new(
        world,
        rules,
        particles,
        (1.0 / config.steps_per_second) as f32,
    )
}

/// The running simulation, with the seed and config it was built from.
#[derive(Resource)]
pub struct SimState {
    pub sim: Simulation,
    pub seed: u64,
    pub config: SimConfig,
}

/// Inserts [`SimState`] and steps it in `FixedUpdate`.
pub struct SimPlugin {
    pub config: SimConfig,
    pub seed: u64,
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        let sim = build_simulation(&self.config, self.seed)
            .expect("the simulation config given to SimPlugin must be valid");
        app.insert_resource(SimState {
            sim,
            seed: self.seed,
            config: self.config,
        })
        .add_systems(Startup, configure_time)
        .add_systems(FixedUpdate, step_simulation)
        .add_systems(Update, restart_on_key);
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

fn step_simulation(mut state: ResMut<SimState>) {
    state.sim.step();
}

/// `R` restarts with the next seed.
pub(crate) fn restart_on_key(keys: Res<ButtonInput<KeyCode>>, mut state: ResMut<SimState>) {
    if !keys.just_pressed(KeyCode::KeyR) {
        return;
    }
    let seed = state.seed.wrapping_add(1);
    match build_simulation(&state.config, seed) {
        Ok(sim) => {
            state.sim = sim;
            state.seed = seed;
        }
        // The config already built once, so this is not expected; keep the running simulation.
        Err(err) => error!("restart with seed {seed} failed: {err:?}"),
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
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins(SimPlugin {
                config: small(),
                seed: 7,
            });
        app
    }

    fn steps(app: &App) -> u64 {
        app.world().resource::<SimState>().sim.step_count()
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
}
