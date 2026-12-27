//! Owns the Potts model inside the app, steps it at a chosen rate and handles the keys that
//! control the run.
//!
//! The rate is in steps per second of real time, whatever the display's frame rate. No time
//! value reaches the model, so its state depends only on the start and the number of steps.

use std::time::Duration;

use bevy::prelude::*;
use gameofme_potts::{Potts, PottsError, PottsParams, standard_setup};

/// The speeds to choose from, in steps per second.
pub const SPEEDS: [u32; 6] = [60, 120, 240, 480, 960, 1920];

/// The speed the program starts at. To start at another pace, change only this line; it must be
/// one of [`SPEEDS`], or the program does not compile.
pub const STARTING_STEPS_PER_SECOND: u32 = 120;

/// The index of [`STARTING_STEPS_PER_SECOND`] in [`SPEEDS`].
pub const STARTING_SPEED: usize = {
    let mut speed = 0;
    while SPEEDS[speed] != STARTING_STEPS_PER_SECOND {
        speed += 1;
    }
    speed
};

/// The most time one frame can advance the run by. A slower frame makes the run slower instead
/// of making it catch up, so a frame takes at most 64 steps at the top speed.
pub const MAX_FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// The two numbers of cells to switch between.
pub const FEW_CELLS: usize = 1;
pub const MANY_CELLS: usize = 50;

/// What a run is built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub seed: u64,
    pub cells: usize,
    /// Whether the cells crawl. Off sets the Act strength to 0.
    pub act: bool,
}

impl Default for Start {
    fn default() -> Self {
        Start {
            seed: 1,
            cells: FEW_CELLS,
            act: true,
        }
    }
}

/// Builds the model at step 0. This is the only place that picks parameters.
pub fn build(start: &Start) -> Result<Potts, PottsError> {
    let mut params = PottsParams::default();
    if !start.act {
        for kind in &mut params.kinds {
            kind.act_strength = 0.0;
        }
    }
    Potts::new(params, &standard_setup(start.cells, start.seed))
}

/// The running model, what it was built from, and how it runs.
#[derive(Resource)]
pub struct PottsState {
    pub potts: Potts,
    pub start: Start,
    /// An index into [`SPEEDS`].
    pub speed: usize,
    /// While true, `FixedUpdate` does not step.
    pub paused: bool,
    /// Goes up by one each time `potts` is replaced.
    pub generation: u64,
}

impl PottsState {
    /// A run at step 0, at the starting speed and not paused.
    pub fn new(start: Start) -> Result<Self, PottsError> {
        Ok(PottsState {
            potts: build(&start)?,
            start,
            speed: STARTING_SPEED,
            paused: false,
            generation: 0,
        })
    }

    /// Replaces the model by a new one at step 0 and keeps the speed and the pause. On `Err`
    /// nothing changes.
    pub fn restart(&mut self, start: Start) -> Result<(), PottsError> {
        self.potts = build(&start)?;
        self.start = start;
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// The chosen speed in steps per second.
    pub fn steps_per_second(&self) -> u32 {
        SPEEDS[self.speed]
    }
}

/// The `Update` systems that may change [`PottsState`]. Systems that show it run after this set,
/// so the frame that handles a key already shows its effect.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PottsWrites;

/// Steps [`PottsState`], which must have been inserted, and handles the run's keys.
pub struct StatePlugin;

impl Plugin for StatePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, (limit_frame_time, apply_speed))
            .add_systems(FixedUpdate, step_model)
            .add_systems(
                Update,
                (
                    handle_keys.in_set(PottsWrites),
                    apply_speed.after(PottsWrites),
                ),
            );
    }
}

fn limit_frame_time(mut time: ResMut<Time<Virtual>>) {
    time.set_max_delta(MAX_FRAME_TIME);
}

/// Makes `FixedUpdate` run at the chosen speed.
fn apply_speed(state: Res<PottsState>, mut time: ResMut<Time<Fixed>>) {
    let timestep = Duration::from_secs_f64(1.0 / f64::from(state.steps_per_second()));
    if time.timestep() != timestep {
        time.set_timestep(timestep);
    }
}

/// One step per fixed timestep, none while paused. `FixedUpdate` itself keeps running during a
/// pause, so no time piles up to be stepped in a burst on resume.
fn step_model(mut state: ResMut<PottsState>) {
    if !state.paused {
        state.potts.step();
    }
}

fn handle_keys(keys: Res<ButtonInput<KeyCode>>, mut state: ResMut<PottsState>) {
    // Keys of one frame that restart add up to one restart.
    let mut start = state.start;
    if keys.just_pressed(KeyCode::KeyR)
        && !keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
    {
        start.seed = start.seed.wrapping_add(1);
    }
    if keys.just_pressed(KeyCode::KeyC) {
        start.cells = if start.cells == FEW_CELLS {
            MANY_CELLS
        } else {
            FEW_CELLS
        };
    }
    if keys.just_pressed(KeyCode::KeyA) {
        start.act = !start.act;
    }
    if keys.any_just_pressed([KeyCode::KeyR, KeyCode::KeyC, KeyCode::KeyA])
        && let Err(err) = state.restart(start)
    {
        error!("restart with {start:?} failed: {err}");
    }

    if keys.just_pressed(KeyCode::Equal) && state.speed + 1 < SPEEDS.len() {
        state.speed += 1;
    }
    if keys.just_pressed(KeyCode::Minus) && state.speed > 0 {
        state.speed -= 1;
    }

    if keys.just_pressed(KeyCode::Space) {
        state.paused = !state.paused;
    }
    if keys.just_pressed(KeyCode::Period) {
        state.paused = true;
        state.potts.step();
    }
}

#[cfg(test)]
mod tests {
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::testing::{headless, state, tap, tap_all, tap_with_shift};

    /// The state hash after `steps` direct steps.
    fn direct(start: &Start, steps: u64) -> u64 {
        let mut potts = build(start).unwrap();
        for _ in 0..steps {
            potts.step();
        }
        potts.state_hash()
    }

    fn run_steps(app: &mut App, steps: u32) {
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..steps {
            app.update();
        }
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    }

    /// The steps that `frames` frames of `frame` each take.
    fn steps_in(app: &mut App, frame: Duration, frames: u32) -> u64 {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(frame));
        let before = state(app).potts.step_count();
        for _ in 0..frames {
            app.update();
        }
        state(app).potts.step_count() - before
    }

    fn set_speed(app: &mut App, speed: usize) {
        app.world_mut().resource_mut::<PottsState>().speed = speed;
        app.update();
    }

    #[test]
    fn the_default_start_is_seed_1_with_one_crawling_cell() {
        let start = Start::default();
        assert_eq!((start.seed, start.cells, start.act), (1, 1, true));
        let potts = build(&start).unwrap();
        assert_eq!(potts.cell_count(), 1);
        assert_eq!(potts.params(), &PottsParams::default());
        assert_eq!(potts.lattice().width(), 200);
    }

    #[test]
    fn act_off_changes_the_act_strength_and_nothing_else() {
        let potts = build(&Start {
            act: false,
            ..Start::default()
        })
        .unwrap();
        let mut expected = PottsParams::default();
        expected.kinds[0].act_strength = 0.0;
        assert_eq!(potts.params(), &expected);
    }

    #[test]
    fn app_steps_equal_direct_steps_and_a_restart_repeats_them() {
        for start in [
            Start::default(),
            Start {
                seed: 7,
                cells: 50,
                act: false,
            },
        ] {
            let mut app = headless(start);
            run_steps(&mut app, 40);
            assert_eq!(state(&app).potts.step_count(), 40);
            let hash = state(&app).potts.state_hash();
            assert_eq!(hash, direct(&start, 40), "{start:?}");

            tap_with_shift(&mut app, KeyCode::KeyR);
            assert_eq!(state(&app).potts.step_count(), 0);
            run_steps(&mut app, 40);
            assert_eq!(state(&app).potts.state_hash(), hash, "{start:?}");
        }
    }

    #[test]
    fn a_second_takes_the_same_steps_at_every_frame_rate() {
        let mut app = headless(Start::default());
        for (speed, rate) in SPEEDS.into_iter().enumerate().take(3) {
            set_speed(&mut app, speed);
            for frames in [60, 120, 144] {
                let frame = Duration::from_secs_f64(1.0 / f64::from(frames));
                let taken = steps_in(&mut app, frame, frames);
                assert!(
                    taken.abs_diff(u64::from(rate)) <= 1,
                    "{taken} steps at {rate} steps/s and {frames} fps"
                );
            }
        }
    }

    #[test]
    fn the_run_starts_at_the_starting_pace() {
        let mut app = headless(Start::default());
        assert_eq!(state(&app).steps_per_second(), STARTING_STEPS_PER_SECOND);
        let taken = steps_in(&mut app, Duration::from_secs_f64(1.0 / 60.0), 60);
        assert!(
            taken.abs_diff(u64::from(STARTING_STEPS_PER_SECOND)) <= 1,
            "{taken} steps"
        );
    }

    #[test]
    fn a_long_frame_takes_no_more_steps_than_the_cap() {
        let mut app = headless(Start::default());
        for (speed, cap) in [(1, 4), (5, 64)] {
            set_speed(&mut app, speed);
            for _ in 0..3 {
                let taken = steps_in(&mut app, Duration::from_secs(1), 1);
                assert!(
                    (cap - 1..=cap + 1).contains(&taken),
                    "{taken} steps at speed {speed}"
                );
            }
        }
    }

    #[test]
    fn a_pause_stops_the_steps_and_leaves_no_burst() {
        let mut app = headless(Start::default());
        set_speed(&mut app, 1);
        let frame = Duration::from_secs_f64(1.0 / 60.0);
        steps_in(&mut app, frame, 5);
        tap(&mut app, KeyCode::Space);
        assert!(state(&app).paused);
        assert_eq!(steps_in(&mut app, frame, 120), 0);

        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        tap(&mut app, KeyCode::Space);
        assert!(!state(&app).paused);
        let first = steps_in(&mut app, frame, 1);
        assert!((1..=3).contains(&first), "{first} steps after the pause");
    }

    #[test]
    fn period_pauses_a_running_model_and_takes_one_step() {
        let mut app = headless(Start::default());
        run_steps(&mut app, 10);
        assert!(!state(&app).paused);
        tap(&mut app, KeyCode::Period);
        assert!(state(&app).paused);
        assert_eq!(state(&app).potts.step_count(), 11);

        // While paused it takes one more and stays paused.
        tap(&mut app, KeyCode::Period);
        assert!(state(&app).paused);
        assert_eq!(state(&app).potts.step_count(), 12);
        assert_eq!(
            state(&app).potts.state_hash(),
            direct(&Start::default(), 12)
        );
        assert_eq!(steps_in(&mut app, Duration::from_millis(16), 10), 0);
    }

    #[test]
    fn the_restart_keys_change_what_they_name() {
        let mut app = headless(Start::default());
        let mut expected = Start::default();
        type Change = fn(&mut Start);
        let presses: [(KeyCode, Change); 6] = [
            (KeyCode::KeyR, |start| start.seed = 2),
            (KeyCode::KeyC, |start| start.cells = 50),
            (KeyCode::KeyA, |start| start.act = false),
            (KeyCode::KeyR, |start| start.seed = 3),
            (KeyCode::KeyC, |start| start.cells = 1),
            (KeyCode::KeyA, |start| start.act = true),
        ];
        for (count, (key, change)) in (1..).zip(presses) {
            run_steps(&mut app, 2);
            tap(&mut app, key);
            change(&mut expected);
            let state = state(&app);
            assert_eq!(state.start, expected, "{key:?}");
            assert_eq!(state.generation, count);
            assert_eq!(state.potts.step_count(), 0);
            assert_eq!(state.potts.state_hash(), direct(&expected, 0));
        }
        run_steps(&mut app, 2);
        tap_with_shift(&mut app, KeyCode::KeyR);
        assert_eq!(state(&app).start, expected);
        assert_eq!(state(&app).generation, 7);
        assert_eq!(state(&app).potts.step_count(), 0);
    }

    #[test]
    fn restart_keys_of_one_frame_add_up_to_one_restart() {
        let mut app = headless(Start::default());
        run_steps(&mut app, 2);
        tap_all(&mut app, &[KeyCode::KeyR, KeyCode::KeyC]);
        let expected = Start {
            seed: 2,
            cells: 50,
            act: true,
        };
        let state = state(&app);
        assert_eq!(state.start, expected);
        assert_eq!(state.generation, 1);
        assert_eq!(state.potts.step_count(), 0);
        assert_eq!(state.potts.state_hash(), direct(&expected, 0));
    }

    #[test]
    fn space_and_period_in_one_frame_take_one_step_and_end_paused() {
        let mut app = headless(Start::default());
        run_steps(&mut app, 3);
        // First from a running model, then from a paused one.
        for step in [4, 5] {
            tap_all(&mut app, &[KeyCode::Space, KeyCode::Period]);
            assert!(state(&app).paused, "step {step}");
            assert_eq!(state(&app).potts.step_count(), step);
        }
    }

    #[test]
    fn either_shift_key_keeps_the_seed_on_a_restart() {
        let mut app = headless(Start::default());
        for (count, shift) in (1..).zip([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
            run_steps(&mut app, 2);
            tap_all(&mut app, &[shift, KeyCode::KeyR]);
            assert_eq!(state(&app).start, Start::default(), "{shift:?}");
            assert_eq!(state(&app).generation, count, "{shift:?}");
            assert_eq!(state(&app).potts.step_count(), 0, "{shift:?}");
        }
    }

    #[test]
    fn a_restart_keeps_the_pause_and_the_speed() {
        let mut app = headless(Start::default());
        tap(&mut app, KeyCode::Space);
        set_speed(&mut app, 4);
        for key in [KeyCode::KeyR, KeyCode::KeyC, KeyCode::KeyA] {
            tap(&mut app, key);
            assert!(state(&app).paused, "{key:?}");
            assert_eq!(state(&app).speed, 4, "{key:?}");
        }
    }

    #[test]
    fn a_failed_restart_changes_nothing() {
        let mut state = PottsState::new(Start::default()).unwrap();
        state.potts.step();
        state.speed = 3;
        state.paused = true;
        let hash = state.potts.state_hash();
        for cells in [0, 5000] {
            let bad = Start {
                seed: 9,
                cells,
                act: false,
            };
            assert!(state.restart(bad).is_err(), "{cells} cells");
            assert_eq!(state.potts.state_hash(), hash);
            assert_eq!(state.potts.step_count(), 1);
            assert_eq!(state.start, Start::default());
            assert_eq!((state.speed, state.paused, state.generation), (3, true, 0));
        }
    }

    #[test]
    fn the_speed_keys_walk_the_speeds_and_the_run_goes_on() {
        assert_eq!(SPEEDS, [60, 120, 240, 480, 960, 1920]);
        let mut app = headless(Start::default());
        set_speed(&mut app, 0);
        run_steps(&mut app, 3);
        let timestep = |app: &App| app.world().resource::<Time<Fixed>>().timestep();
        for speed in [1, 2, 3, 4, 5, 5] {
            tap(&mut app, KeyCode::Equal);
            assert_eq!(state(&app).speed, speed);
            let expected = Duration::from_secs_f64(1.0 / f64::from(SPEEDS[speed]));
            assert_eq!(timestep(&app), expected);
        }
        for speed in [4, 3, 2, 1, 0, 0] {
            tap(&mut app, KeyCode::Minus);
            assert_eq!(state(&app).speed, speed);
        }
        assert_eq!(state(&app).generation, 0);
        assert!(state(&app).potts.step_count() >= 3);
    }

    #[test]
    fn other_keys_leave_the_run_alone() {
        let mut app = headless(Start::default());
        run_steps(&mut app, 3);
        for key in [KeyCode::KeyH, KeyCode::KeyF, KeyCode::KeyN, KeyCode::Tab] {
            tap(&mut app, key);
        }
        let state = state(&app);
        assert_eq!(state.start, Start::default());
        assert_eq!((state.speed, state.paused), (STARTING_SPEED, false));
        assert_eq!((state.generation, state.potts.step_count()), (0, 3));
    }
}
