//! The Cellular Potts window: steps the model of `gameofme-potts` and draws it.
//!
//! This file reads the arguments and assembles the app. It shares the camera with the particle
//! app and nothing else. The design is `docs/design/11-potts-in-bevy.md`.

mod picture;
mod readout;
mod state;

#[cfg(test)]
mod testing;

use std::process::ExitCode;

use bevy::prelude::*;
use gameofme_app::camera::{CameraPlugin, WorldSize};

use crate::picture::{PicturePlugin, SURROUND, grid_size};
use crate::readout::{KEYS, ReadoutPlugin};
use crate::state::{
    FEW_CELLS, MANY_CELLS, PottsState, SPEEDS, STARTING_STEPS_PER_SECOND, Start, StatePlugin,
};

/// The command line, for messages about it.
const USAGE: &str = "usage: gameofme-potts [SEED] [--cells 1|50] [--no-act]";

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub start: Start,
    /// Whether `--help` or `-h` was given.
    pub help: bool,
}

/// Reads the arguments after the program name, in any order. `--cells=N` works like `--cells N`.
///
/// Anything else is an error: one line, without the `error: ` prefix. A request for help wins
/// over any mistake on the line.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Args {
            start: Start::default(),
            help: true,
        });
    }
    let mut seed = None;
    let mut cells = None;
    let mut act = true;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let value = if arg == "--cells" {
            Some(rest.next().map_or("", String::as_str))
        } else {
            arg.strip_prefix("--cells=")
        };
        if let Some(value) = value {
            let count = value
                .parse()
                .ok()
                .filter(|count| [FEW_CELLS, MANY_CELLS].contains(count))
                .ok_or_else(|| format!("--cells must be 1 or 50, got {value:?} ({USAGE})"))?;
            if cells.replace(count).is_some() {
                return Err(format!("--cells given more than once ({USAGE})"));
            }
        } else if arg == "--no-act" {
            act = false;
        } else if arg.starts_with("--") {
            return Err(format!("unknown flag {arg:?} ({USAGE})"));
        } else {
            let number = arg
                .parse()
                .map_err(|_| format!("the seed must be a whole number, got {arg:?} ({USAGE})"))?;
            if seed.replace(number).is_some() {
                return Err(format!("more than one seed given ({USAGE})"));
            }
        }
    }
    let default = Start::default();
    Ok(Args {
        start: Start {
            seed: seed.unwrap_or(default.seed),
            cells: cells.unwrap_or(default.cells),
            act,
        },
        help: false,
    })
}

/// The usage line, the arguments and the keys, ending with a line break.
pub fn help_text() -> String {
    let mut text = format!(
        "{USAGE}\n\
         \n\
         \x20 SEED          the seed of every random draw; a whole number, 1 when absent\n\
         \x20 --cells N     1 cell (the default) or 50\n\
         \x20 --no-act      start with Act off: the cells do not crawl\n\
         \x20 --help, -h    prints this text\n\
         \n\
         speeds: {} steps per second, {STARTING_STEPS_PER_SECOND} at the start\n\
         \n\
         keys:\n",
        SPEEDS.map(|speed| speed.to_string()).join(", "),
    );
    for (key, action) in KEYS {
        text.push_str(&format!("  {key:<14}{action}\n"));
    }
    text
}

/// Adds the model, its picture, the camera and the readout. No window or GPU plugin, so a test
/// can call it on a headless app.
///
/// Panics when no model can be built from `start`, which [`parse_args`] rules out.
pub fn add_potts(app: &mut App, start: Start) {
    let state = PottsState::new(start).expect("the start given to add_potts must be valid");
    app.insert_resource(ClearColor(SURROUND))
        .insert_resource(WorldSize(grid_size(&state.potts)))
        .insert_resource(state)
        .add_plugins((StatePlugin, PicturePlugin, CameraPlugin, ReadoutPlugin));
}

/// The only place that reads the command line, which is empty in a browser. Help goes to stdout
/// and an error to stderr with exit code 1, both before a window opens.
fn main() -> ExitCode {
    // A lossy copy of an argument that is not Unicode is never a valid one, so it is reported.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let start = match parse_args(&args) {
        Ok(Args { help: true, .. }) => {
            print!("{}", help_text());
            return ExitCode::SUCCESS;
        }
        Ok(Args { start, .. }) => start,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(1);
        }
    };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "gameofme potts".into(),
            ..default()
        }),
        ..default()
    }));
    add_potts(&mut app, start);
    app.run();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::headless;

    fn parse(list: &[&str]) -> Result<Args, String> {
        let args: Vec<String> = list.iter().map(|arg| arg.to_string()).collect();
        parse_args(&args)
    }

    fn start(list: &[&str]) -> Start {
        let args = parse(list).unwrap();
        assert!(!args.help);
        args.start
    }

    #[test]
    fn no_arguments_give_the_defaults() {
        assert_eq!(start(&[]), Start::default());
    }

    #[test]
    fn arguments_are_read_in_any_order() {
        let all = Start {
            seed: 42,
            cells: 50,
            act: false,
        };
        assert_eq!(start(&["42", "--cells", "50", "--no-act"]), all);
        assert_eq!(start(&["--no-act", "--cells=50", "42"]), all);
        assert_eq!(start(&["--cells", "1"]), Start::default());
        assert_eq!(start(&["18446744073709551615"]).seed, u64::MAX);
    }

    #[test]
    fn mistakes_are_named_in_one_line_with_the_usage() {
        let cases: [(&[&str], &str); 11] = [
            (&["--cells"], "--cells must be 1 or 50"),
            (&["--cells="], "--cells must be 1 or 50"),
            (&["--cells", "2"], "got \"2\""),
            (&["--cells", "--no-act"], "got \"--no-act\""),
            (
                &["--cells", "1", "--cells=1"],
                "--cells given more than once",
            ),
            (&["--rules", "a.toml"], "unknown flag \"--rules\""),
            (&["abc"], "the seed must be a whole number, got \"abc\""),
            (&["-3"], "got \"-3\""),
            (&["a\nb"], "got \"a\\nb\""),
            (&["18446744073709551616"], "the seed must be a whole number"),
            (&["1", "2"], "more than one seed"),
        ];
        for (list, needle) in cases {
            let message = parse(list).unwrap_err();
            assert!(message.contains(needle), "{list:?}: {message}");
            assert!(message.contains(USAGE), "{list:?}: {message}");
            assert!(!message.contains('\n'), "{list:?}: {message}");
        }
    }

    #[test]
    fn help_wins_over_a_mistake() {
        for list in [
            &["--help"][..],
            &["-h"],
            &["--bogus", "-h"],
            &["x", "--help"],
        ] {
            assert!(parse(list).unwrap().help, "{list:?}");
        }
    }

    #[test]
    fn the_surround_has_the_colour_of_the_design() {
        let mut app = headless(Start::default());
        let surround = app.world().resource::<ClearColor>().0;
        assert_eq!(surround.to_srgba().to_hex(), "#07080C");
        // The camera clears with that colour and not with one of its own.
        let world = app.world_mut();
        let camera = world.query::<&Camera>().single(world).unwrap();
        assert!(matches!(camera.clear_color, ClearColorConfig::Default));
    }

    #[test]
    fn help_names_every_argument_speed_and_key() {
        let help = help_text();
        assert!(help.starts_with(USAGE) && help.ends_with('\n'));
        for flag in ["SEED", "--cells", "--no-act", "--help"] {
            assert!(help.contains(&format!("\n  {flag}")), "{flag}");
        }
        for speed in SPEEDS {
            assert!(help.contains(&speed.to_string()), "{speed}");
        }
        for (key, action) in KEYS {
            assert!(help.contains(&format!("\n  {key:<14}{action}\n")), "{key}");
        }
    }
}
