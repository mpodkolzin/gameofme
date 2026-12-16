//! Shows the seed, particle count, frame rate and step rate in the window title.
//!
//! The step rate is the evidence a person has that the fixed timestep holds whatever the
//! frame rate is.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::simulation::{SimState, SimWrites};

/// Real seconds between title updates.
const TITLE_INTERVAL_SECONDS: f32 = 0.5;

/// The window title, for example
/// `gameofme | seed 1 | 1000 particles | 60 fps | 60 steps/s`.
pub fn format_title(seed: u64, particles: usize, fps: f32, steps_per_second: f32) -> String {
    format!(
        "gameofme | seed {seed} | {particles} particles | {fps:.0} fps | {steps_per_second:.0} steps/s"
    )
}

/// Keeps the window title up to date.
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        // After the writes, so a title written on the frame that handles `R` shows the new seed.
        app.add_systems(Update, update_title.after(SimWrites));
    }
}

/// What has been counted since the title was last written.
#[derive(Default)]
struct TitleStats {
    frames: u32,
    seconds: f32,
    /// Step count when the title was last written.
    last_steps: u64,
    /// `SimState::generation` when the title was last written; a different one means the
    /// simulation was replaced since then, whether or not the seed changed.
    last_generation: Option<u64>,
    /// The step rate last shown.
    steps_per_second: f32,
}

/// Steps per second over an interval, or `None` when the simulation was restarted during it.
///
/// A restart resets the step count, so the difference from the count before it is not a rate.
/// A changed generation is the direct sign; a count that went backwards covers any other reset.
fn measured_step_rate(steps: u64, last_steps: u64, restarted: bool, seconds: f32) -> Option<f32> {
    if restarted || steps < last_steps {
        return None;
    }
    Some((steps - last_steps) as f32 / seconds)
}

fn update_title(
    time: Res<Time<Real>>,
    state: Res<SimState>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    mut stats: Local<TitleStats>,
) {
    stats.frames += 1;
    stats.seconds += time.delta_secs();
    if stats.seconds < TITLE_INTERVAL_SECONDS {
        return;
    }
    let steps = state.sim.step_count();
    let fps = stats.frames as f32 / stats.seconds;
    let restarted = stats
        .last_generation
        .is_some_and(|generation| generation != state.generation);
    // Across a restart the rate cannot be measured, so the previous reading stays for one
    // interval instead of a misleading 0.
    let steps_per_second = measured_step_rate(steps, stats.last_steps, restarted, stats.seconds)
        .unwrap_or(stats.steps_per_second);
    window.title = format_title(
        state.seed,
        state.sim.particles().len(),
        fps,
        steps_per_second,
    );
    *stats = TitleStats {
        frames: 0,
        seconds: 0.0,
        last_steps: steps,
        last_generation: Some(state.generation),
        steps_per_second,
    };
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::simulation::{SimConfig, SimPlugin};

    #[test]
    fn title_matches_the_documented_format() {
        assert_eq!(
            format_title(1, 1000, 60.0, 60.0),
            "gameofme | seed 1 | 1000 particles | 60 fps | 60 steps/s"
        );
    }

    #[test]
    fn title_contains_the_seed_and_the_particle_count() {
        let title = format_title(987_654, 321, 59.6, 30.4);
        assert!(title.contains("seed 987654"), "{title}");
        assert!(title.contains("321 particles"), "{title}");
        assert!(title.contains("60 fps"), "{title}");
        assert!(title.contains("30 steps/s"), "{title}");
    }

    /// A headless app with a primary window, running 60 ms frames.
    ///
    /// Each frame is more than three 60 Hz timesteps, capped to two steps. The first update
    /// has no elapsed time, so update n has seen (n - 1) * 60 ms: the title is written on
    /// update 10 (0.54 s) and then every 9 updates.
    fn headless() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins((
                SimPlugin {
                    config: SimConfig {
                        particles: 20,
                        ..SimConfig::default()
                    },
                    seed: 9,
                    rules: None,
                },
                HudPlugin,
            ))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                60,
            )));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app
    }

    fn title(app: &mut App) -> String {
        let world = app.world_mut();
        world
            .query_filtered::<&Window, With<PrimaryWindow>>()
            .single(world)
            .expect("exactly one primary window")
            .title
            .clone()
    }

    fn updates(app: &mut App, count: usize) {
        for _ in 0..count {
            app.update();
        }
    }

    /// Presses `R` for one frame, the way Bevy's input system would report a key tap.
    fn tap_r(app: &mut App) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyR);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::KeyR);
        keys.clear();
    }

    #[test]
    fn title_is_written_after_half_a_second_with_measured_rates() {
        let mut app = headless();
        let untouched = title(&mut app);
        updates(&mut app, 9);
        assert_eq!(title(&mut app), untouched, "only 0.48 s has passed");

        // Update 10 reaches 0.54 s: 10 frames (the zero-length first one included), 18 steps.
        app.update();
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 19 fps | 33 steps/s"
        );

        // The next window is 9 frames and 18 steps in 0.54 s.
        updates(&mut app, 8);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 19 fps | 33 steps/s",
            "the counters restart after a write"
        );
        app.update();
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 33 steps/s"
        );
    }

    #[test]
    fn title_keeps_the_step_rate_across_a_restart() {
        let mut app = headless();
        updates(&mut app, 19);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 33 steps/s"
        );

        // Restart on update 20, at the start of the third interval. The step count drops
        // from 36 to 0, so by the next write (update 28) it is still below the old count.
        tap_r(&mut app);
        updates(&mut app, 8);
        let state = app.world().resource::<SimState>();
        assert_eq!(state.seed, 10);
        assert_eq!(state.sim.step_count(), 16);
        let after_restart = title(&mut app);
        assert!(!after_restart.contains(" 0 steps/s"), "{after_restart}");
        assert_eq!(
            after_restart,
            "gameofme | seed 10 | 20 particles | 17 fps | 33 steps/s"
        );

        // The interval after that is measured again.
        updates(&mut app, 9);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 10 | 20 particles | 17 fps | 33 steps/s"
        );
    }

    #[test]
    fn title_shows_no_zero_rate_when_restarted_just_before_a_write() {
        let mut app = headless();
        updates(&mut app, 27);
        // Update 28 both restarts and writes the title. The title system runs after the
        // restart, so it shows the new seed, and the step count is no evidence of the rate
        // for this interval.
        tap_r(&mut app);
        let first = title(&mut app);
        assert!(first.contains("seed 10 |"), "{first}");
        assert!(first.ends_with("| 33 steps/s"), "{first}");
        updates(&mut app, 9);
        let second = title(&mut app);
        assert!(second.contains("seed 10 |"), "{second}");
        assert!(second.ends_with("| 33 steps/s"), "{second}");
    }

    /// Presses `Shift+R` for one frame: a restart that keeps the seed.
    fn tap_shift_r(app: &mut App) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::ShiftLeft);
        keys.press(KeyCode::KeyR);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::ShiftLeft);
        keys.release(KeyCode::KeyR);
        keys.clear();
    }

    #[test]
    fn title_keeps_the_step_rate_across_a_same_seed_restart() {
        let mut app = headless();
        updates(&mut app, 18);
        // Update 19 both restarts and writes the title, so the count kept for the next
        // interval is 0 and cannot show a later reset by going backwards.
        tap_shift_r(&mut app);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 33 steps/s"
        );

        // Restart again on update 20 with the same seed. By the write on update 28 the new
        // simulation has taken 16 steps, which is not below 0: only the generation says the
        // 16 steps are not a rate (they would read as 30 steps/s).
        tap_shift_r(&mut app);
        updates(&mut app, 8);
        let state = app.world().resource::<SimState>();
        assert_eq!(state.seed, 9);
        assert_eq!(state.generation, 2);
        assert_eq!(state.sim.step_count(), 16);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 33 steps/s"
        );

        // The interval after that is measured again.
        updates(&mut app, 9);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 33 steps/s"
        );
    }

    #[test]
    fn title_shows_a_zero_step_rate_while_paused() {
        let mut app = headless();
        updates(&mut app, 10);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 19 fps | 33 steps/s"
        );
        app.world_mut().resource_mut::<SimState>().paused = true;
        updates(&mut app, 9);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 0 steps/s"
        );
        app.world_mut().resource_mut::<SimState>().paused = false;
        updates(&mut app, 9);
        assert_eq!(
            title(&mut app),
            "gameofme | seed 9 | 20 particles | 17 fps | 33 steps/s"
        );
    }

    #[test]
    fn step_rate_is_not_measured_across_a_restart() {
        assert_eq!(measured_step_rate(48, 18, false, 0.5), Some(60.0));
        assert_eq!(measured_step_rate(18, 18, false, 0.5), Some(0.0));
        // The count went backwards.
        assert_eq!(measured_step_rate(16, 36, false, 0.5), None);
        // The count passed the old one again, but the seed changed.
        assert_eq!(measured_step_rate(40, 36, true, 0.5), None);
    }
}
