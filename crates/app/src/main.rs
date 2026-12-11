//! Bevy front end: renders the simulation core and hosts the UI.
//!
//! This file only assembles the app. The simulation itself lives in `gameofme-sim`; the
//! modules here step it, draw it and move the camera, and compute no forces.

mod camera;
mod hud;
mod render;
mod simulation;

use bevy::prelude::*;

use crate::camera::CameraPlugin;
use crate::hud::HudPlugin;
use crate::render::RenderPlugin;
use crate::simulation::{SimConfig, SimPlugin};

/// The seed used when none is given on the command line.
const DEFAULT_SEED: u64 = 1;

/// The seed from the first command-line argument, or 1 when it is absent or not a `u64`.
pub fn parse_seed(arg: Option<&str>) -> u64 {
    arg.and_then(|text| text.parse().ok())
        .unwrap_or(DEFAULT_SEED)
}

fn main() {
    let seed = parse_seed(std::env::args().nth(1).as_deref());
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "gameofme".into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(ClearColor(Color::srgb(0.08, 0.08, 0.1)))
        .add_plugins((
            SimPlugin {
                config: SimConfig::default(),
                seed,
            },
            RenderPlugin,
            CameraPlugin,
            HudPlugin,
        ))
        .run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_seed_argument_gives_one() {
        assert_eq!(parse_seed(None), 1);
    }

    #[test]
    fn unparseable_seed_argument_gives_one() {
        assert_eq!(parse_seed(Some("abc")), 1);
        assert_eq!(parse_seed(Some("")), 1);
        assert_eq!(parse_seed(Some("-3")), 1);
        assert_eq!(parse_seed(Some("4.5")), 1);
        assert_eq!(parse_seed(Some("18446744073709551616")), 1);
    }

    #[test]
    fn numeric_seed_argument_is_used() {
        assert_eq!(parse_seed(Some("42")), 42);
        assert_eq!(parse_seed(Some("0")), 0);
        assert_eq!(parse_seed(Some("18446744073709551615")), u64::MAX);
    }
}
