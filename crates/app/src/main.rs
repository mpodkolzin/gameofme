//! Bevy front end: renders the simulation core and hosts the UI.
//!
//! This file only assembles the app. The simulation itself lives in `gameofme-sim`; the
//! modules here step it, draw it and move the camera, and compute no forces.

mod camera;
mod hud;
mod render;
mod simulation;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bevy::prelude::*;
use gameofme_sim::RuleSet;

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

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppArgs {
    /// The seed: the first argument that is not a flag, read by [`parse_seed`].
    pub seed: u64,
    /// The rule file named by `--rules`, if any.
    pub rules: Option<PathBuf>,
}

/// The command line, for messages about it.
const USAGE: &str = "usage: gameofme [SEED] [--rules PATH]";

/// Reads the arguments after the program name: `[SEED] [--rules PATH]`, in either order.
///
/// `--rules PATH` and `--rules=PATH` both name the rule file. The first argument that is not
/// a flag is the seed and is read as leniently as before (anything that is not a `u64`,
/// `-3` included, gives the default); later ones are ignored, as they always were. An
/// argument that starts with `-` and is not a negative number is a flag, and any flag other
/// than `--rules` is an error, as are `--rules` without a path and `--rules` given twice.
/// The error is one line without the `error: ` prefix.
pub fn parse_args(args: &[String]) -> Result<AppArgs, String> {
    let mut seed: Option<&str> = None;
    let mut rules: Option<PathBuf> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let path = if arg == "--rules" {
            match rest.next() {
                Some(path) if !path.is_empty() => path.as_str(),
                _ => return Err(format!("--rules needs a path ({USAGE})")),
            }
        } else if let Some(path) = arg.strip_prefix("--rules=") {
            if path.is_empty() {
                return Err(format!("--rules needs a path ({USAGE})"));
            }
            path
        } else if is_flag(arg) {
            return Err(format!("unknown flag {arg} ({USAGE})"));
        } else {
            seed.get_or_insert(arg);
            continue;
        };
        if rules.is_some() {
            return Err(format!("--rules given more than once ({USAGE})"));
        }
        rules = Some(PathBuf::from(path));
    }
    Ok(AppArgs {
        seed: parse_seed(seed),
        rules,
    })
}

/// Whether an argument is a flag: it starts with `-` and no digit follows, so `-3` is still
/// an (unusable) seed and not an unknown flag.
fn is_flag(arg: &str) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Loads the rule set from a rule file. The error is one line that names the path, without
/// the `error: ` prefix.
pub fn load_rules(path: &Path) -> Result<RuleSet, String> {
    gameofme_rules::load(path)
        .map(|file| file.rules)
        .map_err(|error| error.one_line(path))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Everything that can fail on the user's input happens here, before the window opens.
    let loaded = parse_args(&args).and_then(|args| {
        let rules = args.rules.as_deref().map(load_rules).transpose()?;
        Ok((args.seed, rules))
    });
    let (seed, rules) = match loaded {
        Ok(loaded) => loaded,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(1);
        }
    };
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
                rules,
            },
            RenderPlugin,
            CameraPlugin,
            HudPlugin,
        ))
        .run();
    ExitCode::SUCCESS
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

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    fn parsed(list: &[&str]) -> AppArgs {
        parse_args(&args(list)).unwrap()
    }

    fn rejected(list: &[&str]) -> String {
        parse_args(&args(list)).unwrap_err()
    }

    fn with(seed: u64, rules: Option<&str>) -> AppArgs {
        AppArgs {
            seed,
            rules: rules.map(PathBuf::from),
        }
    }

    /// A path from the workspace root, wherever the tests are run from.
    fn workspace(path: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path)
    }

    #[test]
    fn no_arguments_give_seed_one_and_no_rules() {
        assert_eq!(parsed(&[]), with(1, None));
    }

    #[test]
    fn a_seed_alone_is_read_as_before() {
        assert_eq!(parsed(&["42"]), with(42, None));
        assert_eq!(parsed(&["0"]), with(0, None));
        assert_eq!(parsed(&["18446744073709551615"]), with(u64::MAX, None));
    }

    #[test]
    fn an_unusable_seed_is_still_lenient() {
        for text in ["abc", "", "-3", "4.5", "18446744073709551616"] {
            assert_eq!(parsed(&[text]), with(1, None), "seed {text:?}");
        }
    }

    #[test]
    fn only_the_first_positional_argument_is_the_seed() {
        assert_eq!(parsed(&["5", "9"]), with(5, None));
        assert_eq!(parsed(&["abc", "9"]), with(1, None));
        assert_eq!(
            parsed(&["5", "--rules", "a.toml", "9"]),
            with(5, Some("a.toml"))
        );
    }

    #[test]
    fn rules_flag_works_before_and_after_the_seed() {
        assert_eq!(parsed(&["--rules", "a.toml"]), with(1, Some("a.toml")));
        assert_eq!(parsed(&["7", "--rules", "a.toml"]), with(7, Some("a.toml")));
        assert_eq!(parsed(&["--rules", "a.toml", "7"]), with(7, Some("a.toml")));
    }

    #[test]
    fn rules_flag_accepts_the_equals_form() {
        assert_eq!(parsed(&["--rules=a.toml"]), with(1, Some("a.toml")));
        assert_eq!(parsed(&["7", "--rules=a.toml"]), with(7, Some("a.toml")));
        assert_eq!(parsed(&["--rules=a.toml", "7"]), with(7, Some("a.toml")));
        assert_eq!(
            parsed(&["--rules=dir/a=b.toml"]),
            with(1, Some("dir/a=b.toml"))
        );
    }

    #[test]
    fn the_value_after_rules_is_a_path_whatever_it_looks_like() {
        assert_eq!(parsed(&["--rules", "7"]), with(1, Some("7")));
        assert_eq!(
            parsed(&["--rules", "--odd.toml"]),
            with(1, Some("--odd.toml"))
        );
    }

    #[test]
    fn rules_flag_without_a_path_is_an_error() {
        for list in [
            &["--rules"][..],
            &["7", "--rules"],
            &["--rules="],
            &["--rules", ""],
        ] {
            let message = rejected(list);
            assert!(
                message.contains("--rules needs a path"),
                "{list:?}: {message}"
            );
            assert!(message.contains("usage: gameofme [SEED] [--rules PATH]"));
            assert!(!message.contains('\n'));
        }
    }

    #[test]
    fn rules_flag_given_twice_is_an_error() {
        for list in [
            &["--rules", "a.toml", "--rules", "b.toml"][..],
            &["--rules=a.toml", "--rules=b.toml"],
            &["--rules", "a.toml", "3", "--rules=a.toml"],
        ] {
            let message = rejected(list);
            assert!(
                message.contains("--rules given more than once"),
                "{list:?}: {message}"
            );
        }
    }

    #[test]
    fn an_unknown_flag_is_an_error_that_names_it() {
        for flag in ["--seed", "--rule", "--rulesx", "-r", "--help", "-", "--"] {
            let message = rejected(&["3", flag]);
            assert!(
                message.contains(&format!("unknown flag {flag} ")),
                "{flag}: {message}"
            );
            assert_eq!(rejected(&[flag, "3"]), message);
        }
    }

    #[test]
    fn the_sample_file_loads_its_three_colour_matrix() {
        let rules = load_rules(&workspace("rules/sample.toml")).unwrap();
        assert_eq!(rules.colours(), 3);
        assert_eq!(
            rules.matrix(),
            &[0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4]
        );
        assert_eq!(rules.params(), &gameofme_sim::Params::default());
    }

    #[test]
    fn a_missing_file_is_one_line_naming_the_path() {
        let path = workspace("rules/nope.toml");
        let message = load_rules(&path).unwrap_err();
        assert!(message.starts_with("cannot read "), "{message}");
        assert_eq!(message.matches("nope.toml").count(), 1, "{message}");
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert_eq!(message.lines().count(), 1);
    }

    #[test]
    fn a_bad_weight_names_the_path_the_row_and_the_column() {
        let path = workspace("crates/rules/tests/fixtures/bad_weight.toml");
        let message = load_rules(&path).unwrap_err();
        assert!(
            message.starts_with(&format!("{}: ", path.display())),
            "{message}"
        );
        assert!(message.contains("1.5"), "{message}");
        assert!(message.contains("row 1"), "{message}");
        assert!(message.contains("column 2"), "{message}");
        assert_eq!(message.lines().count(), 1);
    }

    #[test]
    fn a_syntax_error_is_one_line_naming_the_path() {
        let dir = std::env::temp_dir().join(format!("gameofme-app-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.toml");
        std::fs::write(&path, "format = 1\nname = \n").unwrap();
        let message = load_rules(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        let message = message.unwrap_err();
        assert!(
            message.starts_with(&format!("{}: ", path.display())),
            "{message}"
        );
        assert!(message.contains("line 2"), "{message}");
        assert!(!message.contains('|'), "{message}");
        assert_eq!(message.lines().count(), 1, "{message}");
    }
}
