//! Bevy front end: renders the simulation core and hosts the UI.
//!
//! This file only assembles the app. The simulation itself lives in `gameofme-sim`; the
//! modules here step it, draw it and move the camera, and compute no forces.

mod camera;
mod controls;
mod edit;
mod host;
mod hud;
mod panel;
mod render;
mod simulation;

#[cfg(test)]
mod adaptation_tests;
// Added by the verifier: tests only, compiled only for `cargo test`.
#[cfg(test)]
mod verifier_m6;
#[cfg(test)]
mod verifier_m7;

use bevy::prelude::*;
use gameofme_sim::RuleSet;

use crate::camera::CameraPlugin;
use crate::controls::{ControlsPlugin, LibraryEntry};
use crate::host::{Host, HostRes, NativeHost};
use crate::hud::HudPlugin;
use crate::panel::PanelPlugin;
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
    /// The value of `--rules`, if any. What it names is the host's business: a file on a
    /// desktop.
    pub rules: Option<String>,
    /// Whether `--help` or `-h` was given.
    pub help: bool,
}

/// The command line, for messages about it.
pub(crate) const USAGE: &str = "usage: gameofme [SEED] [--rules PATH]";

/// Reads the arguments after the program name: `[SEED] [--rules VALUE]`, in either order,
/// and `--help` or `-h` anywhere.
///
/// `--rules VALUE` and `--rules=VALUE` both name the rule set. The first argument that is not
/// a flag is the seed and is read as leniently as before (anything that is not a `u64`,
/// `-3` included, gives the default); later ones are ignored, as they always were. An
/// argument that starts with `-` and is not a negative number is a flag, and any flag other
/// than `--rules`, `--help` and `-h` is an error, as are `--rules` without a value and
/// `--rules` given twice. The error is one line without the `error: ` prefix.
///
/// A request for help wins over any mistake elsewhere on the line: the result is then `Ok`
/// with `help` set, and the seed and rules are whatever was read without error. The argument
/// straight after `--rules` is always its value, so `--rules --help` names a rule set.
pub fn parse_args(args: &[String]) -> Result<AppArgs, String> {
    let mut seed: Option<&str> = None;
    let mut rules: Option<String> = None;
    let mut help = false;
    let mut mistake: Option<String> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let value = if arg == "--rules" {
            match rest.next() {
                Some(value) if !value.is_empty() => Ok(value.as_str()),
                _ => Err(format!("--rules needs a path ({USAGE})")),
            }
        } else if let Some(value) = arg.strip_prefix("--rules=") {
            if value.is_empty() {
                Err(format!("--rules needs a path ({USAGE})"))
            } else {
                Ok(value)
            }
        } else if arg == "--help" || arg == "-h" {
            help = true;
            continue;
        } else if is_flag(arg) {
            Err(format!("unknown flag {arg} ({USAGE})"))
        } else {
            seed.get_or_insert(arg);
            continue;
        };
        match value {
            Ok(_) if rules.is_some() => {
                mistake.get_or_insert(format!("--rules given more than once ({USAGE})"));
            }
            Ok(value) => rules = Some(value.to_owned()),
            Err(message) => {
                mistake.get_or_insert(message);
            }
        }
    }
    match mistake {
        Some(message) if !help => Err(message),
        _ => Ok(AppArgs {
            seed: parse_seed(seed),
            rules,
            help,
        }),
    }
}

/// Whether an argument is a flag: it starts with `-` and no digit follows, so `-3` is still
/// an (unusable) seed and not an unknown flag.
fn is_flag(arg: &str) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Everything start-up worked out, ready for [`add_game`].
#[derive(Debug, Clone, PartialEq)]
pub struct AppSetup {
    pub seed: u64,
    pub config: SimConfig,
    /// The `--rules` value: its rule set and the name the host gave it.
    pub rules: Option<(RuleSet, String)>,
    /// The rule library: every entry the host has that loaded, in the host's order.
    pub library: Vec<LibraryEntry>,
    /// The first status line: the library report, for example `library: 12 entries`, or
    /// `library: 10 entries, 2 skipped` when some did not load.
    pub status: String,
    /// One line per library entry that was skipped because it did not load. Start-up runs
    /// before there is a logger, so the game logs these once it has one.
    pub warnings: Vec<String>,
}

/// What start-up asks `main` to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    /// Open the app with this setup. Boxed because the setup is some 200 bytes and `Help` is
    /// none, which is the size difference clippy's `large_enum_variant` allows and no more.
    Run(Box<AppSetup>),
    /// Show [`help_text`] and stop.
    Help,
}

/// Reads the host's arguments, and resolves `--rules` and the library through the host.
///
/// It does not print and does not exit: what an error means on this platform is for `main`
/// to decide. The error is one line without the `error: ` prefix. When help is asked for,
/// nothing is loaded.
///
/// A rule set the user named with `--rules` that does not load is an error. The library is
/// not: an entry that does not load is skipped and counted in the status line, and a host
/// with no library at all gives an empty one and a status line that starts `no library:`.
pub fn setup_from_args(host: &dyn Host) -> Result<Launch, String> {
    let args = parse_args(&host.args()?)?;
    if args.help {
        return Ok(Launch::Help);
    }
    let rules = args
        .rules
        .as_deref()
        .map(|value| host.load_rules(value))
        .transpose()?;
    let mut library = Vec::new();
    let mut warnings = Vec::new();
    let status = match host.library() {
        Ok(files) => {
            for entry in files {
                match entry.file {
                    Ok(file) => library.push(LibraryEntry {
                        name: entry.name,
                        rules: file.rules,
                    }),
                    Err(message) => warnings.push(format!("library entry skipped: {message}")),
                }
            }
            let entries = match library.len() {
                1 => "1 entry".to_owned(),
                count => format!("{count} entries"),
            };
            match warnings.len() {
                0 => format!("library: {entries}"),
                skipped => format!("library: {entries}, {skipped} skipped"),
            }
        }
        Err(message) => format!("no library: {message}"),
    };
    Ok(Launch::Run(Box::new(AppSetup {
        seed: args.seed,
        config: SimConfig::default(),
        rules,
        library,
        status,
        warnings,
    })))
}

/// The usage line, the arguments and the keys, ending with a line break.
pub fn help_text() -> String {
    format!(
        "{USAGE}\n\
         \n\
         \x20 SEED          places the particles; a whole number, 1 when absent or unusable\n\
         \x20 --rules PATH  runs the rule file at PATH instead of random rules\n\
         \x20 --help, -h    prints this text\n\
         \n\
         keys:\n\
         \x20 arrows        move the cursor over the matrix or the parameters\n\
         \x20 Tab           switch the cursor between the matrix and the parameters\n\
         \x20 = / -         raise / lower the selected value\n\
         \x20 Shift+= / -   the same in fine steps\n\
         \x20 N             new random weights, restart at this seed\n\
         \x20 ] / [         next / previous library rule set, restart at this seed\n\
         \x20 S             save the rule set to saved-rules/\n\
         \x20 Space         pause or resume\n\
         \x20 .             one step, while paused\n\
         \x20 R             restart with the next seed\n\
         \x20 Shift+R       restart with the same seed\n\
         \x20 H             hide or show the panel\n\
         \x20 F             reset the view\n\
         \x20 left-drag     pan\n\
         \x20 scroll        zoom\n"
    )
}

/// Adds the clear colour, [`HostRes`] and the six game plugins. No window or GPU plugin, so a
/// test can call it on a headless app.
pub fn add_game(app: &mut App, setup: AppSetup, host: Box<dyn Host>) {
    let (rules, named) = setup.rules.unzip();
    app.insert_resource(ClearColor(Color::srgb(0.08, 0.08, 0.1)))
        .insert_resource(HostRes(host))
        .add_plugins((
            SimPlugin {
                config: setup.config,
                seed: setup.seed,
                rules,
            },
            ControlsPlugin {
                seed: setup.seed,
                named,
                library: setup.library,
                status: setup.status,
                warnings: setup.warnings,
            },
            RenderPlugin,
            CameraPlugin,
            HudPlugin,
            PanelPlugin,
        ));
}

/// The one place that decides what start-up's result means on a desktop: help goes to
/// stdout, an error to stderr with exit code 1, and both end before a window opens.
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let host = NativeHost::default();
    let setup = match setup_from_args(&host) {
        Ok(Launch::Run(setup)) => *setup,
        Ok(Launch::Help) => {
            print!("{}", help_text());
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(1);
        }
    };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "gameofme".into(),
            ..default()
        }),
        ..default()
    }));
    add_game(&mut app, setup, Box::new(host));
    app.run();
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
            rules: rules.map(str::to_owned),
            help: false,
        }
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
        for flag in [
            "--seed", "--rule", "--rulesx", "-r", "--helpx", "-help", "-H", "-", "--",
        ] {
            let message = rejected(&["3", flag]);
            assert!(
                message.contains(&format!("unknown flag {flag} ")),
                "{flag}: {message}"
            );
            assert_eq!(rejected(&[flag, "3"]), message);
        }
    }

    #[test]
    fn help_is_accepted_anywhere_on_the_line() {
        let help = |seed, rules: Option<&str>| AppArgs {
            help: true,
            ..with(seed, rules)
        };
        for flag in ["--help", "-h"] {
            assert_eq!(parsed(&[flag]), help(1, None), "{flag}");
            assert_eq!(parsed(&[flag, "7"]), help(7, None), "{flag}");
            assert_eq!(parsed(&["7", flag]), help(7, None), "{flag}");
            assert_eq!(
                parsed(&["7", "--rules", "a.toml", flag]),
                help(7, Some("a.toml")),
                "{flag}"
            );
            assert_eq!(
                parsed(&[flag, "--rules=a.toml", "7"]),
                help(7, Some("a.toml")),
                "{flag}"
            );
            assert_eq!(parsed(&[flag, flag]), help(1, None), "{flag}");
        }
        assert!(!parsed(&["7"]).help);
    }

    #[test]
    fn help_wins_over_a_mistake_elsewhere_on_the_line() {
        for list in [
            &["--help", "--bogus"][..],
            &["--bogus", "--help"],
            &["-h", "--rules"],
            &["--rules=", "-h"],
            &["--rules", "a.toml", "--rules", "b.toml", "--help"],
        ] {
            assert!(parsed(list).help, "{list:?}");
        }
    }

    #[test]
    fn the_argument_after_rules_is_its_value_even_when_it_reads_as_help() {
        assert_eq!(parsed(&["--rules", "--help"]), with(1, Some("--help")));
        assert_eq!(parsed(&["--rules", "-h"]), with(1, Some("-h")));
        assert_eq!(parsed(&["--rules=--help"]), with(1, Some("--help")));
    }

    #[test]
    fn help_text_has_the_usage_the_arguments_and_the_keys() {
        let text = help_text();
        assert!(
            text.starts_with("usage: gameofme [SEED] [--rules PATH]\n"),
            "{text}"
        );
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"), "{text:?}");
        for needle in [
            "SEED",
            "--rules",
            "--help",
            "-h",
            "keys:",
            "  arrows ",
            "  Tab ",
            "  = / - ",
            "  Shift+= / - ",
            "  N ",
            "  ] / [ ",
            "  S ",
            "cursor",
            "fine steps",
            "random weights",
            "library",
            "saved-rules/",
            "  Space ",
            "  . ",
            "  R ",
            "  Shift+R ",
            "  H ",
            "hide or show the panel",
            "  F ",
            "drag",
            "scroll",
            "pause",
            "one step",
            "next seed",
            "same seed",
        ] {
            assert!(text.contains(needle), "{needle:?} not in {text}");
        }
        assert!(text.is_ascii());
        assert!(text.lines().all(|line| line.len() <= 80), "{text}");
    }

    use crate::host::{LibraryFile, MemoryHost};

    /// A path from the workspace root as text, wherever the tests are run from.
    fn workspace(path: &str) -> String {
        format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))
    }

    const SAMPLE_MATRIX: [f32; 9] = [0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4];

    /// A host without files whose library is the named entries of `rules/`.
    fn memory_host(list: &[&str], library: &[&str]) -> MemoryHost {
        MemoryHost {
            args: args(list),
            library: library
                .iter()
                .map(|name| {
                    let text =
                        std::fs::read_to_string(workspace(&format!("rules/{name}.toml"))).unwrap();
                    (name.to_string(), text)
                })
                .collect(),
            ..MemoryHost::default()
        }
    }

    /// The native host on the repository's `rules/`, with a command line given by the test.
    /// Its save directory does not exist and no test here saves.
    struct NativeWithArgs(Vec<String>, NativeHost);

    fn native_with_args(list: &[&str]) -> NativeWithArgs {
        let host = NativeHost {
            library_dir: workspace("rules").into(),
            save_dir: workspace("target/no-saves-from-main-tests").into(),
        };
        NativeWithArgs(args(list), host)
    }

    impl Host for NativeWithArgs {
        fn args(&self) -> Result<Vec<String>, String> {
            Ok(self.0.clone())
        }

        fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
            self.1.load_rules(value)
        }

        fn library(&self) -> Result<Vec<LibraryFile>, String> {
            self.1.library()
        }

        fn save(
            &self,
            _base: &str,
            _description: &str,
            _rules: &RuleSet,
        ) -> Result<String, String> {
            panic!("start-up saves nothing")
        }
    }

    /// A host whose arguments cannot be read.
    struct NoArgs;

    impl Host for NoArgs {
        fn args(&self) -> Result<Vec<String>, String> {
            Err("argument 2 is not valid UTF-8".into())
        }

        fn load_rules(&self, _value: &str) -> Result<(RuleSet, String), String> {
            panic!("no rules are loaded when the arguments cannot be read")
        }

        fn library(&self) -> Result<Vec<LibraryFile>, String> {
            panic!("no library is read when the arguments cannot be read")
        }

        fn save(
            &self,
            _base: &str,
            _description: &str,
            _rules: &RuleSet,
        ) -> Result<String, String> {
            panic!("start-up saves nothing")
        }
    }

    /// A host with arguments and no library at all.
    struct NoLibrary(Vec<String>);

    impl Host for NoLibrary {
        fn args(&self) -> Result<Vec<String>, String> {
            Ok(self.0.clone())
        }

        fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
            Err(format!("nothing is named {value} here"))
        }

        fn library(&self) -> Result<Vec<LibraryFile>, String> {
            Err("rules/ not found".into())
        }

        fn save(
            &self,
            _base: &str,
            _description: &str,
            _rules: &RuleSet,
        ) -> Result<String, String> {
            panic!("start-up saves nothing")
        }
    }

    fn run_setup(launch: Result<Launch, String>) -> AppSetup {
        match launch {
            Ok(Launch::Run(setup)) => *setup,
            other => panic!("expected a setup to run, got {other:?}"),
        }
    }

    #[test]
    fn setup_without_arguments_is_seed_one_random_rules_and_the_default_config() {
        let setup = run_setup(setup_from_args(&memory_host(&[], &[])));
        assert_eq!(
            setup,
            AppSetup {
                seed: 1,
                config: SimConfig::default(),
                rules: None,
                library: Vec::new(),
                status: "library: 0 entries".to_owned(),
                warnings: Vec::new(),
            }
        );
    }

    /// The twelve rule files of `rules/`, in file-name order.
    const LIBRARY_NAMES: [&str; 12] = [
        "archipelago",
        "boil",
        "chain",
        "chasers",
        "continents",
        "cycle",
        "drifters",
        "droplets",
        "frost",
        "herds",
        "hot-gas",
        "sample",
    ];

    #[test]
    fn setup_with_the_native_host_has_the_twelve_entry_library() {
        let setup = run_setup(setup_from_args(&native_with_args(&[])));
        assert_eq!(setup.status, "library: 12 entries");
        assert!(setup.warnings.is_empty(), "{:?}", setup.warnings);
        let names: Vec<&str> = setup.library.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, LIBRARY_NAMES);
        for entry in &setup.library {
            let path = workspace(&format!("rules/{}.toml", entry.name));
            let file = gameofme_rules::load(path.as_ref()).unwrap();
            assert_eq!(entry.rules, file.rules, "{}", entry.name);
            // The sample and the dynamic entries `cycle` and `chain` have three colours, the
            // rest six.
            let colours = match entry.name.as_str() {
                "sample" | "cycle" | "chain" => 3,
                _ => 6,
            };
            assert_eq!(entry.rules.colours(), colours, "{}", entry.name);
        }
        assert_eq!(setup.seed, 1);
        assert_eq!(setup.rules, None);
    }

    #[test]
    fn setup_takes_the_library_in_the_host_s_order_under_the_host_s_names() {
        let host = memory_host(&["4"], &["sample", "herds"]);
        let setup = run_setup(setup_from_args(&host));
        assert_eq!(setup.status, "library: 2 entries");
        assert!(setup.warnings.is_empty());
        let names: Vec<&str> = setup.library.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["sample", "herds"]);
        assert_eq!(setup.library[0].rules.matrix(), &SAMPLE_MATRIX);

        let one = run_setup(setup_from_args(&memory_host(&[], &["herds"])));
        assert_eq!(one.status, "library: 1 entry");
    }

    #[test]
    fn setup_skips_a_library_entry_that_does_not_load_and_says_so() {
        let mut host = memory_host(&["4"], &["sample", "herds"]);
        host.library
            .insert(1, ("broken".into(), "format = 1\nname = \n".into()));
        host.library.push(("worse".into(), "matrix = 3".into()));
        let setup = run_setup(setup_from_args(&host));
        assert_eq!(setup.status, "library: 2 entries, 2 skipped");
        let names: Vec<&str> = setup.library.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["sample", "herds"]);
        assert_eq!(setup.warnings.len(), 2);
        assert!(
            setup.warnings[0].starts_with("library entry skipped: broken: "),
            "{:?}",
            setup.warnings
        );
        assert!(
            setup.warnings[1].starts_with("library entry skipped: worse: "),
            "{:?}",
            setup.warnings
        );
        assert!(setup.warnings.iter().all(|line| line.lines().count() == 1));
        assert_eq!(setup.seed, 4);
    }

    #[test]
    fn setup_without_a_library_is_still_ok_and_says_why() {
        let setup = run_setup(setup_from_args(&NoLibrary(args(&["3"]))));
        assert_eq!(setup.seed, 3);
        assert!(setup.library.is_empty());
        assert_eq!(setup.status, "no library: rules/ not found");
        assert!(setup.status.starts_with("no library:"));
        assert!(setup.warnings.is_empty());

        // The native host with a library directory that is not there.
        let mut host = native_with_args(&["3"]);
        host.1.library_dir = workspace("no-such-rules").into();
        let setup = run_setup(setup_from_args(&host));
        assert!(setup.library.is_empty());
        assert!(setup.status.starts_with("no library: "), "{}", setup.status);
        assert!(
            setup.status.ends_with("no-such-rules/ not found"),
            "{}",
            setup.status
        );

        // A rule set the user named is still fatal.
        let named = setup_from_args(&NoLibrary(args(&["--rules", "x"]))).unwrap_err();
        assert_eq!(named, "nothing is named x here");
    }

    #[test]
    fn setup_with_a_memory_host_resolves_rules_by_library_name() {
        let host = memory_host(&["4", "--rules", "herds"], &["sample", "herds"]);
        let setup = run_setup(setup_from_args(&host));
        assert_eq!(setup.seed, 4);
        assert_eq!(setup.config, SimConfig::default());
        let (rules, name) = setup.rules.unwrap();
        assert_eq!(name, "herds");
        assert_eq!(rules.colours(), 6);
        let herds = gameofme_rules::load(workspace("rules/herds.toml").as_ref()).unwrap();
        assert_eq!(rules, herds.rules);
    }

    /// A converting rule file as a host without files holds it: text under a name.
    const CYCLE_TOML: &str = r#"format = 2
name = "cycle"
description = "Three colours; each converts the next on contact."
matrix = [[0.3, 0.6, -0.4], [-0.4, 0.3, 0.6], [0.6, -0.4, 0.3]]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

[conversion]
radius = 20.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.2 },
    { by = 1, from = 2, to = 1, probability = 0.2 },
    { by = 2, from = 0, to = 2, probability = 0.2 },
]
"#;

    #[test]
    fn rules_with_conversions_reach_the_simulation_with_the_seed_as_chance_seed() {
        use bevy::input::mouse::AccumulatedMouseScroll;
        use bevy::time::TimeUpdateStrategy;
        use bevy::window::PrimaryWindow;
        use gameofme_sim::{Conversion, Simulation, World as SimWorld, colour_counts};

        use crate::simulation::SimState;

        let host = MemoryHost {
            args: args(&["--rules", "cycle", "11"]),
            library: vec![("cycle".to_owned(), CYCLE_TOML.to_owned())],
            ..MemoryHost::default()
        };
        let setup = run_setup(setup_from_args(&host));
        assert_eq!(setup.seed, 11);
        let (rules, name) = setup.rules.clone().unwrap();
        assert_eq!(name, "cycle");
        let conversions = rules.conversions().expect("start-up kept the conversions");
        assert_eq!(conversions.radius(), 20.0);
        assert_eq!(conversions.rules().len(), 3);
        assert_eq!(
            conversions.rules()[2],
            Conversion {
                by: 2,
                from: 0,
                to: 2,
                probability: 0.2,
                gain: 0.0,
            }
        );
        // The library entry carries them too.
        assert_eq!(setup.library.len(), 1);
        assert_eq!(setup.library[0].rules, rules);

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(Assets::<Mesh>::default())
            .insert_resource(Assets::<ColorMaterial>::default())
            .insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        add_game(&mut app, setup, Box::new(host));
        app.update();

        let state = app.world().resource::<SimState>();
        assert_eq!(state.seed, 11);
        assert_eq!(state.sim.rules(), &rules);
        assert_eq!(state.rules.as_ref(), Some(&rules));
        assert_eq!(state.sim.rules().conversions(), rules.conversions());
        assert_eq!(state.sim.chance_seed(), 11);

        // The run is the one the core builds from that seed, conversions included.
        let mut twin = Simulation::from_seed(
            SimWorld::new(1600.0, 900.0).unwrap(),
            rules.clone(),
            1000,
            1.0_f32 / 60.0,
            11,
        )
        .unwrap();
        let spawned = colour_counts(twin.particles(), 3);
        while app.world().resource::<SimState>().sim.step_count() < 60 {
            app.update();
        }
        for _ in 0..60 {
            twin.step();
        }
        let state = app.world().resource::<SimState>();
        assert_eq!(state.sim.particles(), twin.particles());
        let counts = colour_counts(state.sim.particles(), 3);
        assert_eq!(counts, colour_counts(twin.particles(), 3));
        assert_ne!(counts, spawned, "nothing converted in 60 steps");
        assert_eq!(counts.iter().sum::<u32>(), 1000);

        // The panel shows the block.
        let world = app.world_mut();
        let spans: String = world
            .query::<&TextSpan>()
            .iter(world)
            .map(|span| span.0.as_str())
            .collect();
        assert!(spans.contains("rules: cycle"), "{spans}");
        assert!(spans.contains("conversion  radius 20\n"), "{spans}");
        assert!(spans.contains("   2 + 0 -> 2   p 0.2\n"), "{spans}");
    }

    #[test]
    fn the_setup_is_boxed_in_launch_because_it_is_large() {
        // Clippy's `large_enum_variant` fires above a 200-byte difference between variants,
        // and the setup was 200 bytes on a 64-bit target when it was boxed.
        assert_eq!(std::mem::size_of::<Launch>(), std::mem::size_of::<usize>());
    }

    #[test]
    fn setup_with_the_native_host_carries_the_seed_and_the_rule_file() {
        let sample = workspace("rules/sample.toml");
        let host = native_with_args(&["5", "--rules", &sample]);
        let setup = run_setup(setup_from_args(&host));
        assert_eq!(setup.seed, 5);
        let (rules, name) = setup.rules.unwrap();
        assert_eq!(name, "sample");
        assert_eq!(rules.matrix(), &SAMPLE_MATRIX);
        assert_eq!(setup.library.len(), 12);
        assert_eq!(setup.status, "library: 12 entries");
    }

    #[test]
    fn setup_reports_a_rule_set_the_host_cannot_load() {
        let missing = workspace("rules/nope.toml");
        let native = setup_from_args(&native_with_args(&["--rules", &missing])).unwrap_err();
        assert!(native.starts_with("cannot read "), "{native}");
        assert!(native.contains("nope.toml"), "{native}");
        assert_eq!(native.lines().count(), 1);

        // The same path means nothing to a host without files.
        let sample = workspace("rules/sample.toml");
        let memory = setup_from_args(&memory_host(&["--rules", &sample], &["sample"])).unwrap_err();
        assert_eq!(memory, format!("no library entry named {sample}"));
    }

    #[test]
    fn setup_passes_on_argument_errors() {
        let message = setup_from_args(&memory_host(&["--seed"], &[])).unwrap_err();
        assert!(message.contains("unknown flag --seed "), "{message}");
        assert_eq!(
            setup_from_args(&NoArgs).unwrap_err(),
            "argument 2 is not valid UTF-8"
        );
    }

    #[test]
    fn setup_gives_help_without_loading_anything() {
        for list in [
            &["--help"][..],
            &["-h"],
            &["7", "-h"],
            // Help wins even when the rule set named beside it does not exist.
            &["--rules", "nope", "--help"],
        ] {
            let launch = setup_from_args(&memory_host(list, &[]));
            assert_eq!(launch, Ok(Launch::Help), "{list:?}");
        }
    }

    #[test]
    fn add_game_builds_the_whole_game_on_a_headless_app() {
        use std::time::Duration;

        use bevy::input::mouse::AccumulatedMouseScroll;
        use bevy::time::TimeUpdateStrategy;
        use bevy::window::PrimaryWindow;

        use crate::controls::{Controls, Origin};
        use crate::panel::PanelRoot;
        use crate::render::ParticleMesh;
        use crate::simulation::{SimState, build_simulation_with_rules};

        let host = memory_host(&["5", "--rules", "sample"], &["herds", "sample"]);
        let setup = run_setup(setup_from_args(&host));
        let (sample, _) = setup.rules.clone().unwrap();
        let library = setup.library.clone();
        assert_eq!(library.len(), 2);

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(Assets::<Mesh>::default())
            .insert_resource(Assets::<ColorMaterial>::default());
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let saves = host.saves.clone();
        add_game(&mut app, setup, Box::new(host));
        app.update();

        let world = app.world_mut();
        let state = world.resource::<SimState>();
        assert_eq!(state.seed, 5);
        assert_eq!(state.config, SimConfig::default());
        assert_eq!(state.rules.as_ref(), Some(&sample));
        assert_eq!(state.sim.rules().matrix(), &SAMPLE_MATRIX);
        assert_eq!(state.sim.particles().len(), 1000);
        let fresh = build_simulation_with_rules(&SimConfig::default(), 5, &sample).unwrap();
        assert_eq!(state.sim.particles(), fresh.particles());

        assert_eq!(
            world.resource::<ClearColor>().0,
            Color::srgb(0.08, 0.08, 0.1)
        );
        // The host handed to the game is the one in the resource.
        let held = &world.resource::<HostRes>().0;
        assert_eq!(held.args().unwrap(), ["5", "--rules", "sample"]);
        assert_eq!(held.load_rules("sample").unwrap().0, sample);

        // The controls start from what start-up worked out.
        assert_eq!(
            world.resource::<Controls>(),
            &Controls::new(
                5,
                Some("sample".to_owned()),
                library.clone(),
                "library: 2 entries".to_owned()
            )
        );
        assert_eq!(
            world.resource::<Controls>().origin,
            Origin::Named {
                name: "sample".to_owned()
            }
        );

        let cameras = world.query::<&Camera2d>().iter(world).count();
        assert_eq!(cameras, 1);
        let meshes = world
            .query_filtered::<&Mesh2d, With<ParticleMesh>>()
            .iter(world)
            .count();
        assert_eq!(meshes, 1);
        let panels = world
            .query_filtered::<&Text, With<PanelRoot>>()
            .iter(world)
            .count();
        assert_eq!(panels, 1);
        // The panel shows the rule set start-up named.
        let spans: String = world
            .query::<&TextSpan>()
            .iter(world)
            .map(|span| span.0.as_str())
            .collect();
        assert!(spans.contains("rules: sample"), "{spans}");
        assert!(spans.contains("library: 2 entries"), "{spans}");
        // The title is the HUD's: it is written once half a second has passed.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            300,
        )));
        for _ in 0..3 {
            app.update();
        }
        let world = app.world_mut();
        let title = &world
            .query_filtered::<&Window, With<PrimaryWindow>>()
            .single(world)
            .unwrap()
            .title;
        assert!(title.contains("seed 5"), "{title}");
        assert!(world.resource::<SimState>().sim.step_count() > 0);

        // The editing keys are wired: `]` switches to the first library entry, a nudge
        // edits it, and `S` saves through the host that was handed in.
        for key in [KeyCode::BracketRight, KeyCode::Equal, KeyCode::KeyS] {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(key);
            app.update();
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(key);
            keys.clear();
        }
        let world = app.world();
        let state = world.resource::<SimState>();
        assert_eq!(state.seed, 5);
        assert_eq!(state.sim.rules().colours(), 6);
        let herds = &library[0].rules;
        assert_ne!(state.sim.rules(), herds);
        assert_eq!(state.sim.rules().matrix()[1..], herds.matrix()[1..]);
        let controls = world.resource::<Controls>();
        assert_eq!(controls.library_index, Some(0));
        assert_eq!(controls.status, "saved memory:herds-001.toml");
        let saved = saves.lock().unwrap().clone();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, "herds-001.toml");
        assert_eq!(
            &gameofme_rules::parse(&saved[0].1).unwrap().rules,
            state.sim.rules()
        );
    }
}
