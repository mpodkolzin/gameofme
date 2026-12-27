//! A headless app for the tests of every module: the whole program without a window or a GPU.

use std::time::Duration;

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::window::PrimaryWindow;

use crate::add_potts;
use crate::state::{PottsState, Start};

/// The program after its first frame. Time stands still until the test sets another
/// `TimeUpdateStrategy`.
pub fn headless(start: Start) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Image>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseScroll>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    add_potts(&mut app, start);
    app.world_mut().spawn((Window::default(), PrimaryWindow));
    app.update();
    app
}

pub fn state(app: &App) -> &PottsState {
    app.world().resource::<PottsState>()
}

/// Runs one frame in which `key` went down, then lets it go.
pub fn tap(app: &mut App, key: KeyCode) {
    tap_all(app, &[key]);
}

/// The same with a shift key held.
pub fn tap_with_shift(app: &mut App, key: KeyCode) {
    tap_all(app, &[KeyCode::ShiftLeft, key]);
}

/// Runs one frame in which all of `pressed` went down, then lets them go.
pub fn tap_all(app: &mut App, pressed: &[KeyCode]) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    for &key in pressed {
        keys.press(key);
    }
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release_all();
    keys.clear();
}
