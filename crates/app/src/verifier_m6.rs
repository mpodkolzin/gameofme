//! VERIFIER TESTS for milestone 6 (interactive controls). Added by the verifier, not by the
//! implementer; nothing here is production code. The module lives inside the crate because
//! the app is a binary and its items are private to it.
//!
//! Files these tests create go under `target/verifier-m6/`, never into the repository's
//! `saved-rules/` and never into the system temp directory.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::window::PrimaryWindow;
use gameofme_rules::RuleFile;
use gameofme_sim::{Params, Rng, RuleSet, SimError};

use crate::controls::{
    Action, Controls, ControlsPlugin, LibraryEntry, Origin, UNSAVED_STATUS, apply_action,
};
use crate::edit::{Direction, ParamField, Step, Target, nudge};
use crate::host::{Host, HostRes, LibraryFile, MemoryHost, NativeHost};
use crate::panel::{PanelModel, PanelPlugin, PanelRoot, panel_model};
use crate::simulation::{SimConfig, SimPlugin, SimState, build_simulation_with_rules};
use crate::{Launch, add_game, setup_from_args};

use Direction::{Down, Up};
use Step::{Coarse, Fine};

const SEED: u64 = 7;

// ---------------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------------

/// A fresh, empty directory `target/verifier-m6/<tag>`. Left in place afterwards on purpose
/// when `keep` is what the test wants; otherwise the test removes it.
fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/verifier-m6")
        .join(tag);
    make_writable(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if path.exists() {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

fn make_writable(dir: &Path) {
    #[cfg(unix)]
    {
        set_mode(dir, 0o755);
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    set_mode(&entry.path(), 0o755);
                }
            }
        }
    }
}

fn workspace(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn small() -> SimConfig {
    SimConfig {
        particles: 40,
        ..SimConfig::default()
    }
}

/// A native host whose arguments are given, not read from the test process.
struct NativeWith {
    args: Vec<String>,
    native: NativeHost,
}

impl Host for NativeWith {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(self.args.clone())
    }
    fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
        self.native.load_rules(value)
    }
    fn library(&self) -> Result<Vec<LibraryFile>, String> {
        self.native.library()
    }
    fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String> {
        self.native.save(base, description, rules)
    }
}

fn native(library_dir: PathBuf, save_dir: PathBuf, args: &[&str]) -> NativeWith {
    NativeWith {
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        native: NativeHost {
            library_dir,
            save_dir,
        },
    }
}

/// A headless app with the simulation, the controls and the panel.
fn headless(
    host: Box<dyn Host>,
    rules: Option<(RuleSet, String)>,
    library: Vec<LibraryEntry>,
) -> App {
    let mut app = App::new();
    let (rules, named) = rules.unzip();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_micros(
            16_667,
        )))
        .insert_resource(HostRes(host))
        .add_plugins((
            SimPlugin {
                config: small(),
                seed: SEED,
                rules,
            },
            ControlsPlugin {
                seed: SEED,
                named,
                library,
                status: "library: test".to_owned(),
                warnings: Vec::new(),
            },
            PanelPlugin,
        ));
    app.update();
    app
}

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

fn controls(app: &App) -> &Controls {
    app.world().resource::<Controls>()
}

fn text_of(model: &PanelModel) -> String {
    model.spans.iter().map(|span| span.text.as_str()).collect()
}

fn drawn_text(app: &mut App) -> String {
    let world = app.world_mut();
    let root = world
        .query_filtered::<Entity, With<PanelRoot>>()
        .single(world)
        .unwrap();
    let children: Vec<Entity> = world
        .get::<Children>(root)
        .map(|children| children.iter().collect())
        .unwrap_or_default();
    children
        .iter()
        .map(|entity| world.get::<TextSpan>(*entity).unwrap().0.clone())
        .collect()
}

fn default_params() -> Params {
    Params::default()
}

fn flat(colours: usize, weight: f32) -> RuleSet {
    RuleSet::new(colours, vec![weight; colours * colours], default_params()).unwrap()
}

fn entry(name: &str, rules: RuleSet) -> LibraryEntry {
    LibraryEntry {
        name: name.to_owned(),
        rules,
    }
}

/// What must hold after every frame or action, whatever was pressed.
fn assert_sound(state: &SimState, controls: &Controls, context: &str) {
    let rules = state.sim.rules();
    let colours = rules.colours();
    if let Some(pinned) = &state.rules {
        assert_eq!(pinned, rules, "{context}: pinned rules are not in force");
    }
    for target in [controls.cursor, controls.parked] {
        if let Target::Weight { subject, other } = target {
            assert!(
                subject < colours && other < colours,
                "{context}: cursor {target:?} outside {colours} colours"
            );
        }
    }
    let particles = state.sim.particles();
    assert!(
        particles.positions().iter().all(|p| p.is_finite())
            && particles.velocities().iter().all(|v| v.is_finite()),
        "{context}: a particle is not finite"
    );
    assert!(
        particles
            .colours()
            .iter()
            .all(|c| usize::from(*c) < colours),
        "{context}: a particle colour is outside the rule set"
    );
    let model = panel_model(state, controls);
    let selected = model.spans.iter().filter(|span| span.selected).count();
    assert_eq!(selected, 1, "{context}: {selected} selected spans");
    if state.rules.is_none() {
        assert!(
            !controls.edited,
            "{context}: edited while nothing is pinned"
        );
    }
}

// ---------------------------------------------------------------------------------------
// 1. nudge: extreme and subnormal loaded values, 1 and 256 colours
// ---------------------------------------------------------------------------------------

/// Loaded values a rule file may legally hold for a parameter.
fn extreme_values() -> Vec<f32> {
    vec![
        0.0,
        f32::MIN_POSITIVE,
        1.0e-30,
        0.000_4,
        0.000_5,
        0.000_6,
        0.049_999_9,
        0.05,
        0.15,
        0.999_999_94,
        1.0,
        9.999_999,
        10.0,
        10.000_001,
        24.999_998,
        25.0,
        299.999_97,
        300.0,
        300.000_03,
        999.999_94,
        1000.0,
        1_999.999_9,
        2000.0,
        2_000.000_1,
        5000.0,
        16_384.0,
        1_048_576.0,
        2_097_152.0,
        16_777_216.0,
        16_777_218.0,
        1.0e9,
        1.0e12,
        9.2e15,
        9.223_372e15,
        9.3e15,
        1.0e19,
        1.0e30,
        f32::MAX,
    ]
}

/// The upper limit of design 1.5's table: a neighbour for the two inner radii.
fn upper_limit(field: ParamField, params: &Params) -> f32 {
    match field {
        ParamField::RRepel => params.r_peak,
        ParamField::RPeak => params.r_attract,
        ParamField::RAttract => 300.0,
        ParamField::ForceStrength => 1000.0,
        ParamField::Friction => 10.0,
        ParamField::MaxSpeed => 2000.0,
    }
}

#[test]
fn verifier_nudge_on_extreme_loaded_parameters_never_fails_and_never_moves_the_wrong_way() {
    let values = extreme_values();
    let mut checked = 0u64;
    let mut stuck_down: Vec<String> = Vec::new();
    for colours in [1usize, 256] {
        let matrix = vec![0.25; colours * colours];
        for &force in &values {
            for &radius in &values {
                // Radii in every legal order made from two values, the others extreme too.
                for (r_repel, r_peak, r_attract) in [
                    (radius, radius, radius),
                    (0.0, radius, radius),
                    (0.0, 0.0, radius),
                    (radius.min(force), radius.max(force), radius.max(force)),
                    (radius.min(force), radius.min(force), radius.max(force)),
                ] {
                    let params = Params {
                        r_repel,
                        r_peak,
                        r_attract,
                        force_strength: force,
                        friction: force,
                        max_speed: radius,
                    };
                    // The 256-colour matrix is only worth one pass per parameter set.
                    if colours == 256 && force != radius {
                        continue;
                    }
                    let rules = RuleSet::new(colours, matrix.clone(), params)
                        .unwrap_or_else(|error| panic!("{params:?} is not legal: {error}"));
                    for field in ParamField::ALL {
                        for direction in [Up, Down] {
                            for step in [Coarse, Fine] {
                                let before = field.get(rules.params());
                                let after = nudge(&rules, Target::Param(field), direction, step)
                                    .unwrap_or_else(|error| {
                                        panic!(
                                            "{field:?} {direction:?} {step:?} on {params:?}: \
                                             {error}"
                                        )
                                    });
                                checked += 1;
                                let now = field.get(after.params());
                                assert_eq!(after.colours(), colours);
                                assert_eq!(after.matrix(), rules.matrix());
                                for other in ParamField::ALL {
                                    if other != field {
                                        assert_eq!(
                                            other.get(after.params()).to_bits(),
                                            other.get(&params).to_bits(),
                                            "{field:?} moved {other:?} in {params:?}"
                                        );
                                    }
                                }
                                match direction {
                                    Up => {
                                        assert!(now >= before, "{field:?} up: {before} -> {now}");
                                        // An edit never moves a value further out of range.
                                        let upper = upper_limit(field, &params);
                                        if before >= upper {
                                            assert_eq!(now, before, "{field:?} above its limit");
                                        } else {
                                            assert!(now <= upper, "{field:?}: {now}");
                                        }
                                    }
                                    Down => {
                                        assert!(now <= before, "{field:?} down: {before} -> {now}");
                                        assert!(now >= 0.0);
                                        let floor = match field {
                                            ParamField::RPeak => r_repel,
                                            ParamField::RAttract => r_peak,
                                            _ => 0.0,
                                        };
                                        // "comes down on down": above its lower limit a
                                        // value must be lowered by a press.
                                        if before > floor && now == before {
                                            stuck_down.push(format!(
                                                "{field:?} {step:?} at {before:?} (floor \
                                                 {floor:?}) in {params:?}"
                                            ));
                                        }
                                    }
                                }
                                assert!(now == 0.0 || now.is_normal(), "{field:?}: {now:?}");
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 100_000, "only {checked} nudges were checked");
    assert!(
        stuck_down.is_empty(),
        "{} values above their lower limit could not be lowered, for example:\n{}",
        stuck_down.len(),
        stuck_down[..stuck_down.len().min(8)].join("\n")
    );
}

#[test]
fn verifier_nudge_on_subnormal_and_edge_weights_lands_on_the_grid_inside_the_range() {
    let subnormal = f32::from_bits(1);
    let weights = [
        0.0,
        -0.0,
        subnormal,
        -subnormal,
        f32::MIN_POSITIVE,
        -f32::MIN_POSITIVE,
        f32::from_bits(0x007f_ffff),
        1.0e-30,
        0.004_999_9,
        0.005,
        0.005_000_1,
        -0.005,
        0.094_999_99,
        0.095,
        0.999_999_94,
        -0.999_999_94,
        0.99,
        0.995,
        1.0,
        -1.0,
        0.4375,
        -0.4375,
        0.1 + 0.2,
        0.700_000_05,
    ];
    for colours in [1usize, 256] {
        let last = colours - 1;
        let target = Target::Weight {
            subject: last,
            other: last,
        };
        let index = colours * colours - 1;
        for &weight in &weights {
            let mut matrix = vec![0.25; colours * colours];
            matrix[index] = weight;
            let rules = RuleSet::new(colours, matrix, default_params()).unwrap();
            for direction in [Up, Down] {
                for (step, size) in [(Coarse, 100i64), (Fine, 10)] {
                    let after = nudge(&rules, target, direction, step).unwrap();
                    let now = after.matrix()[index];
                    assert_eq!(after.params(), rules.params());
                    let moved = after
                        .matrix()
                        .iter()
                        .zip(rules.matrix())
                        .enumerate()
                        .filter(|(_, (a, b))| a.to_bits() != b.to_bits())
                        .map(|(at, _)| at)
                        .collect::<Vec<_>>();
                    assert!(
                        moved.is_empty() || moved == [index],
                        "{weight:?}: other weights moved: {moved:?}"
                    );
                    assert!((-1.0..=1.0).contains(&now), "{weight:?} -> {now:?}");
                    assert!(now == 0.0 || now.is_normal(), "{weight:?} -> {now:?}");
                    let at_limit = match direction {
                        Up => weight >= 1.0,
                        Down => weight <= -1.0,
                    };
                    if at_limit {
                        assert_eq!(now.to_bits(), weight.to_bits());
                        continue;
                    }
                    match direction {
                        Up => assert!(now > weight, "{weight:?} up {step:?} -> {now:?}"),
                        Down => assert!(now < weight, "{weight:?} down {step:?} -> {now:?}"),
                    }
                    // On the grid: the nearest f32 to a whole number of steps.
                    let units = (f64::from(now) * 1000.0).round() as i64;
                    assert_eq!(
                        units % size,
                        0,
                        "{weight:?} {direction:?} {step:?} -> {now:?}"
                    );
                    assert_eq!(now, (units as f64 / 1000.0) as f32);
                    // And within one step of where it started.
                    let distance = (f64::from(now) - f64::from(weight)).abs();
                    assert!(
                        distance <= size as f64 / 1000.0 + 1e-6,
                        "{weight:?} {direction:?} {step:?} -> {now:?}"
                    );
                    // A saved file would read the short decimal.
                    let text = format!("{now:?}");
                    assert!(text.len() <= 5, "{weight:?} -> {text}");
                }
            }
        }
        // A cell outside the matrix is refused, whatever the colour count.
        let rules = flat(colours, 0.25);
        for (subject, other) in [(colours, 0), (0, colours), (usize::MAX, usize::MAX)] {
            assert_eq!(
                nudge(&rules, Target::Weight { subject, other }, Up, Fine),
                Err(SimError::ColourOutOfRange)
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// 2. the save path
// ---------------------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn verifier_save_into_a_read_only_directory_fails_cleanly_and_works_once_it_is_writable() {
    let dir = scratch("read-only");
    let save_dir = dir.join("saved-rules");
    std::fs::create_dir_all(&save_dir).unwrap();
    set_mode(&save_dir, 0o555);

    let host = native(dir.join("no-library"), save_dir.clone(), &[]);
    let mut app = headless(Box::new(host), None, Vec::new());
    tap(&mut app, &[KeyCode::Equal]);
    let edited = state(&app).sim.rules().clone();
    tap(&mut app, &[KeyCode::KeyS]);

    let status = controls(&app).status.clone();
    assert!(status.starts_with("save failed: "), "{status}");
    assert_eq!(status.lines().count(), 1, "{status}");
    assert!(status.contains("saved-rules"), "{status}");
    assert_eq!(controls(&app).last_saved, None);
    assert_eq!(std::fs::read_dir(&save_dir).unwrap().count(), 0);
    assert_eq!(state(&app).sim.rules(), &edited);
    // The edits are still guarded, and the simulation still steps.
    tap(&mut app, &[KeyCode::KeyN]);
    assert_eq!(controls(&app).status, UNSAVED_STATUS);
    assert_eq!(state(&app).sim.rules(), &edited);
    let before = state(&app).sim.step_count();
    app.update();
    assert_eq!(state(&app).sim.step_count(), before + 1);

    // A read-only parent, so the directory itself cannot be created.
    let parent = dir.join("locked");
    std::fs::create_dir_all(&parent).unwrap();
    set_mode(&parent, 0o555);
    let host = native(dir.join("no-library"), parent.join("saved-rules"), &[]);
    let mut second = headless(Box::new(host), None, Vec::new());
    tap(&mut second, &[KeyCode::KeyS]);
    let status = controls(&second).status.clone();
    assert!(status.starts_with("save failed: "), "{status}");
    assert_eq!(status.lines().count(), 1, "{status}");
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
    set_mode(&parent, 0o755);

    // Writable again: the same app saves under the first number.
    set_mode(&save_dir, 0o755);
    tap(&mut app, &[KeyCode::KeyS]);
    let path = save_dir.join("random-7-001.toml");
    assert_eq!(controls(&app).status, format!("saved {}", path.display()));
    assert_eq!(gameofme_rules::load(&path).unwrap().rules, edited);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn verifier_save_with_every_number_taken_fails_cleanly_and_touches_no_file() {
    let dir = scratch("full-range");
    let save_dir = dir.join("saved-rules");
    std::fs::create_dir_all(&save_dir).unwrap();
    for number in 1..=999 {
        std::fs::write(
            save_dir.join(format!("random-7-{number:03}.toml")),
            number.to_string(),
        )
        .unwrap();
    }
    let host = native(dir.join("no-library"), save_dir.clone(), &[]);
    let mut app = headless(Box::new(host), None, Vec::new());
    tap(&mut app, &[KeyCode::Equal]);
    let edited = state(&app).sim.rules().clone();

    let start = Instant::now();
    tap(&mut app, &[KeyCode::KeyS]);
    let took = start.elapsed();
    println!("verifier: S with all 999 numbers taken, 6 colours: {took:?} for the frame");

    let status = controls(&app).status.clone();
    assert!(status.starts_with("save failed: "), "{status}");
    assert_eq!(status.lines().count(), 1, "{status}");
    assert!(status.contains("random-7-999.toml"), "{status}");
    assert_eq!(controls(&app).last_saved, None);
    assert_eq!(std::fs::read_dir(&save_dir).unwrap().count(), 999);
    for number in [1, 500, 999] {
        let text =
            std::fs::read_to_string(save_dir.join(format!("random-7-{number:03}.toml"))).unwrap();
        assert_eq!(text, number.to_string());
    }
    assert_eq!(state(&app).sim.rules(), &edited);

    // One number freed in the middle: the next save takes exactly that one.
    std::fs::remove_file(save_dir.join("random-7-500.toml")).unwrap();
    tap(&mut app, &[KeyCode::KeyS]);
    let path = save_dir.join("random-7-500.toml");
    assert_eq!(controls(&app).status, format!("saved {}", path.display()));
    assert_eq!(gameofme_rules::load(&path).unwrap().rules, edited);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Loads `file_name` through the native host as `--rules` would, nudges, saves, and returns
/// the status line and the files in the save directory.
fn save_from_a_file_called(tag: &str, file_name: &str) -> (String, String, Vec<String>, RuleSet) {
    let dir = scratch(tag);
    let source = dir.join(file_name);
    std::fs::copy(workspace("rules/sample.toml"), &source)
        .unwrap_or_else(|error| panic!("cannot create {file_name:?}: {error}"));
    let save_dir = dir.join("saved-rules");
    let host = native(dir.join("no-library"), save_dir.clone(), &[]);
    let (rules, name) = host
        .load_rules(source.to_str().unwrap())
        .unwrap_or_else(|error| panic!("{file_name:?} does not load: {error}"));
    let mut app = headless(Box::new(host), Some((rules, name.clone())), Vec::new());
    tap(&mut app, &[KeyCode::Equal]);
    tap(&mut app, &[KeyCode::KeyS]);
    let status = controls(&app).status.clone();
    let mut files: Vec<String> = std::fs::read_dir(&save_dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let rules = state(&app).sim.rules().clone();
    for saved in &files {
        let loaded = gameofme_rules::load(&save_dir.join(saved))
            .unwrap_or_else(|error| panic!("{saved} from {file_name:?} does not load: {error}"));
        assert_eq!(loaded.rules, rules, "{file_name:?}");
        assert_eq!(format!("{}.toml", loaded.name), *saved, "{file_name:?}");
        assert!(loaded.description.contains(&name), "{file_name:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
    (name, status, files, rules)
}

#[test]
fn verifier_a_rule_set_from_an_oddly_named_file_can_be_saved() {
    let long_ok = "x".repeat(200);
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "spaces",
            "My Rules v2.toml".to_owned(),
            "my-rules-v2-001.toml",
        ),
        ("capitals", "HERDS.toml".to_owned(), "herds-001.toml"),
        ("dots", "a.b.c.toml".to_owned(), "a-b-c-001.toml"),
        ("dot-only", ".toml".to_owned(), "-toml-001.toml"),
        ("dash", "-x.toml".to_owned(), "-x-001.toml"),
        (
            "unicode",
            "\u{dc}BER gr\u{f6}\u{df}e \u{89c4}\u{5219} \u{1f600}.toml".to_owned(),
            "-ber-gr--e------001.toml",
        ),
        (
            "all-unicode",
            "\u{89c4}\u{5219}.toml".to_owned(),
            "---001.toml",
        ),
        ("quotes", "a\"b'c\\d.toml".to_owned(), "a-b-c-d-001.toml"),
        ("newline", "x\ny\tz\r.toml".to_owned(), "x-y-z--001.toml"),
        (
            "control",
            "a\u{1}b\u{7f}c\u{1b}.toml".to_owned(),
            "a-b-c--001.toml",
        ),
        ("no-extension", "plain".to_owned(), "plain-001.toml"),
        (
            "saved-again",
            "random-7-001.toml".to_owned(),
            "random-7-001-001.toml",
        ),
        ("long", format!("{long_ok}.toml"), ""),
    ];
    for (tag, file_name, expected) in cases {
        let (name, status, files, _) = save_from_a_file_called(&format!("odd-{tag}"), &file_name);
        let expected = if expected.is_empty() {
            format!("{long_ok}-001.toml")
        } else {
            expected.to_owned()
        };
        assert_eq!(
            files,
            std::slice::from_ref(&expected),
            "{file_name:?} ({name:?}): {status}"
        );
        assert!(status.starts_with("saved "), "{file_name:?}: {status}");
        assert!(status.ends_with(&expected), "{file_name:?}: {status}");
        assert_eq!(status.lines().count(), 1, "{file_name:?}: {status:?}");
    }
}

/// QUESTION FOR THE DESIGN (1.8), kept as a failing test only if this is judged a defect:
/// a rule file whose name is near the file system's 255-byte limit loads with `--rules`,
/// but its save name `<stem>-NNN.toml` is four bytes longer and cannot be created.
#[test]
fn verifier_a_rule_set_from_a_file_with_a_very_long_name_fails_to_save_in_one_clean_line() {
    let stem = "y".repeat(250);
    let (name, status, files, _) =
        save_from_a_file_called("odd-very-long", &format!("{stem}.toml"));
    assert_eq!(name, stem);
    println!("verifier: save from a 250-character file stem: {status}");
    // Whichever way it goes it must be clean: a saved file, or one line and nothing written.
    if files.is_empty() {
        assert!(status.starts_with("save failed: "), "{status}");
        assert_eq!(status.lines().count(), 1, "{status}");
    } else {
        assert!(status.starts_with("saved "), "{status}");
    }
}

/// Every character a file stem or a library name could hold goes into the saved file's
/// description. Whatever it is, the save must not fail because of it.
#[test]
fn verifier_no_character_in_the_origin_name_makes_a_save_fail() {
    let rules = flat(3, 0.4);
    let mut failures = Vec::new();
    let mut tried = 0;
    let singles = (1u32..0x3100)
        .chain([
            0xfeff, 0xfffd, 0xffff, 0x1f600, 0x10_ffff, 0xe000, 0x2028, 0x2029,
        ])
        .filter_map(char::from_u32);
    let names = singles
        .map(|c| format!("a{c}b"))
        .chain(
            [
                "\r\n",
                "\r",
                "\"\"\"",
                "'''",
                "\\",
                "\\u0041",
                "#",
                "a = 1",
                "[x]",
                "\u{0}",
                " ",
                "\t",
                "trailing ",
                " leading",
                "\"",
                "'",
            ]
            .map(str::to_owned),
        )
        .collect::<Vec<_>>();
    for name in names {
        tried += 1;
        let mut state = SimState {
            sim: build_simulation_with_rules(&small(), SEED, &rules).unwrap(),
            seed: SEED,
            config: small(),
            rules: Some(rules.clone()),
            paused: false,
            generation: 0,
        };
        let mut controls = Controls::new(SEED, Some(name.clone()), Vec::new(), String::new());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let saved = host.saved();
        if saved.len() != 1 {
            failures.push(format!("{name:?}: {}", controls.status));
            continue;
        }
        let file = gameofme_rules::parse(&saved[0].1).unwrap();
        assert_eq!(file.rules, rules);
        assert!(file.description.contains(&name), "{name:?}");
        assert_eq!(
            controls.status.lines().count(),
            1,
            "{name:?}: {:?}",
            controls.status
        );
    }
    assert!(tried > 12_000);
    assert!(
        failures.is_empty(),
        "{} of {tried} names could not be saved, for example:\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
}

// ---------------------------------------------------------------------------------------
// 3. the unsaved-edits guard, against an independent model
// ---------------------------------------------------------------------------------------

/// Random sequences of every action plus `R`, `Shift+R` and pause. The model: edits made by
/// a nudge are "at risk" until a save holds those exact rules. A replacement of at-risk
/// rules is only allowed as the second of two identical discarding actions in a row, and
/// the first of the two must change nothing but the status.
#[test]
fn verifier_the_guard_never_lets_unsaved_edits_go_without_a_second_press() {
    let library = vec![
        entry("alpha", flat(6, 0.1)),
        entry("one", flat(1, 0.3)),
        entry("three", flat(3, -0.2)),
        entry("big", flat(256, 0.05)),
    ];
    let mut rng = Rng::new(60_606);
    let mut discards = 0;
    let mut warnings = 0;
    for round in 0..300 {
        let start = match round % 3 {
            0 => None,
            1 => Some(flat(3, 0.4)),
            _ => Some(flat(6, 1.0)),
        };
        let sim = match &start {
            Some(rules) => build_simulation_with_rules(&small(), SEED, rules),
            None => crate::simulation::build_simulation(&small(), SEED),
        }
        .unwrap();
        let mut state = SimState {
            sim,
            seed: SEED,
            config: small(),
            rules: start.clone(),
            paused: false,
            generation: 0,
        };
        let lib = if round % 5 == 4 {
            Vec::new()
        } else {
            library.clone()
        };
        let mut controls = Controls::new(
            SEED,
            start.as_ref().map(|_| "start".to_owned()),
            lib,
            String::new(),
        );
        let good = MemoryHost::default();
        let failing = MemoryHost {
            fail_saves: true,
            ..MemoryHost::default()
        };
        let mut at_risk = false;
        let mut saved: Vec<RuleSet> = Vec::new();
        let mut previous: Option<Action> = None;
        let mut log: Vec<String> = Vec::new();

        for _ in 0..60 {
            let pick = rng.next_below(100);
            let before_rules = state.sim.rules().clone();
            let before_generation = state.generation;
            // Not an `Action`: the run-control keys change the state directly.
            if pick < 12 {
                match pick % 4 {
                    0 => state.restart(state.seed.wrapping_add(1)).unwrap(),
                    1 => state.restart(state.seed).unwrap(),
                    2 => state.paused = !state.paused,
                    _ => state.sim.step(),
                }
                log.push(format!("run-control {}", pick % 4));
                if state.rules.is_some() {
                    assert_eq!(state.sim.rules(), &before_rules, "R lost pinned rules");
                } else {
                    // Unpinned: nothing was edited, so nothing is at risk.
                    assert!(!at_risk, "{log:?}");
                }
                assert_sound(&state, &controls, &format!("round {round}: {log:?}"));
                // `previous` is deliberately left alone: a run-control key is not an
                // `Action`, and the app does not let it cancel a pending discard. Whether it
                // should is a question in the verifier's report, not asserted here.
                continue;
            }
            let action = match pick {
                12..=39 => Action::Nudge(
                    if rng.next_below(2) == 0 { Up } else { Down },
                    if rng.next_below(2) == 0 { Coarse } else { Fine },
                ),
                40..=54 => Action::Randomise,
                55..=64 => Action::Library(1),
                65..=72 => Action::Library(-1),
                73..=82 => Action::Save,
                83..=90 => Action::MoveCursor {
                    dx: rng.next_below(5) as i32 - 2,
                    dy: rng.next_below(5) as i32 - 2,
                },
                91..=95 => Action::ToggleFocus,
                _ => Action::TogglePanel,
            };
            let host: &MemoryHost = if rng.next_below(4) == 0 {
                &failing
            } else {
                &good
            };
            let saves_before = good.saved().len();
            apply_action(&mut state, &mut controls, host, action);
            log.push(format!("{action:?}"));
            let context = format!("round {round}: {log:?}");
            assert_sound(&state, &controls, &context);
            assert!(failing.saved().is_empty());

            let replaced = state.generation != before_generation;
            let unsaved = at_risk && !saved.contains(&before_rules);
            match action {
                Action::Nudge(..) => {
                    assert!(!replaced, "{context}");
                    if state.sim.rules() != &before_rules {
                        at_risk = true;
                    }
                }
                Action::Randomise | Action::Library(_) => {
                    if replaced {
                        discards += 1;
                        assert!(
                            !unsaved || previous == Some(action),
                            "unsaved edits were discarded by one press: {context}"
                        );
                        at_risk = false;
                        assert!(!controls.edited, "{context}");
                    } else {
                        assert_eq!(state.sim.rules(), &before_rules, "{context}");
                        if unsaved && !controls.library.is_empty() {
                            warnings += 1;
                            assert_eq!(controls.status, UNSAVED_STATUS, "{context}");
                        }
                    }
                }
                Action::Save => {
                    assert!(!replaced, "{context}");
                    assert_eq!(state.sim.rules(), &before_rules, "{context}");
                    let now = good.saved();
                    if now.len() > saves_before {
                        assert_eq!(now.len(), saves_before + 1);
                        let file = gameofme_rules::parse(&now.last().unwrap().1).unwrap();
                        assert_eq!(&file.rules, state.sim.rules(), "{context}");
                        saved.push(file.rules);
                    } else if std::ptr::eq(host, &good) {
                        assert!(
                            controls.status.starts_with("already saved as "),
                            "{context}: {}",
                            controls.status
                        );
                        assert!(saved.contains(state.sim.rules()), "{context}");
                    } else {
                        assert!(
                            controls.status.starts_with("save failed: ")
                                || controls.status.starts_with("already saved as "),
                            "{context}: {}",
                            controls.status
                        );
                    }
                }
                _ => {
                    assert!(!replaced, "{context}");
                    assert_eq!(state.sim.rules(), &before_rules, "{context}");
                }
            }
            // The same action twice in a row only counts when the first one warned.
            previous = if replaced { None } else { Some(action) };
        }
    }
    assert!(discards > 500, "only {discards} replacements happened");
    assert!(warnings > 100, "only {warnings} guard warnings were seen");
}

// ---------------------------------------------------------------------------------------
// 4. keys: several in one frame, pause with edits, switches and restarts
// ---------------------------------------------------------------------------------------

const ALL_KEYS: [KeyCode; 19] = [
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::Tab,
    KeyCode::Equal,
    KeyCode::Minus,
    KeyCode::KeyN,
    KeyCode::BracketRight,
    KeyCode::BracketLeft,
    KeyCode::KeyS,
    KeyCode::KeyH,
    KeyCode::KeyR,
    KeyCode::Space,
    KeyCode::Period,
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
    KeyCode::KeyF,
    KeyCode::Escape,
];

#[test]
fn verifier_any_keys_in_any_frame_keep_the_app_sound() {
    let library = vec![
        entry("alpha", flat(6, 0.1)),
        entry("big", flat(256, 0.05)),
        entry("one", flat(1, 0.3)),
        entry("three", flat(3, -0.2)),
    ];
    let host = MemoryHost::default();
    let mut app = headless(Box::new(host.clone()), None, library);
    let mut rng = Rng::new(424_242);
    let mut seen_colours = std::collections::BTreeSet::new();
    let mut paused_frames = 0;

    // Every key at once, first.
    tap(&mut app, &ALL_KEYS);
    assert_sound(state(&app), controls(&app), "every key at once");

    for frame in 0..1500 {
        let count = [0, 1, 1, 1, 2, 3, 6][rng.next_below(7) as usize];
        let mut pressed = Vec::new();
        for _ in 0..count {
            pressed.push(ALL_KEYS[rng.next_below(ALL_KEYS.len() as u32) as usize]);
        }
        let before_steps = state(&app).sim.step_count();
        let before_generation = state(&app).generation;
        let was_paused = state(&app).paused;
        tap(&mut app, &pressed);

        let context = format!("frame {frame}, keys {pressed:?}");
        assert_sound(state(&app), controls(&app), &context);
        seen_colours.insert(state(&app).sim.rules().colours());
        // What is drawn is the model of this very frame.
        let model = panel_model(state(&app), controls(&app));
        assert_eq!(drawn_text(&mut app), text_of(&model), "{context}");
        // A paused frame takes no step unless `.` was pressed or the run was replaced.
        if was_paused && state(&app).generation == before_generation {
            paused_frames += 1;
            let stepped = state(&app).sim.step_count() - before_steps;
            let period = pressed.contains(&KeyCode::Period);
            let resumed = pressed.contains(&KeyCode::Space);
            assert!(
                stepped == u64::from(period && !resumed),
                "{context}: {stepped} steps while paused"
            );
        }
    }
    assert_eq!(
        seen_colours.into_iter().collect::<Vec<_>>(),
        [1, 3, 6, 256],
        "the fuzz did not visit every library entry"
    );
    assert!(paused_frames > 100, "only {paused_frames} paused frames");
    assert!(!host.saved().is_empty());
    for (name, text) in host.saved() {
        let file = gameofme_rules::parse(&text).unwrap();
        assert_eq!(format!("{}.toml", file.name), name);
    }
}

#[test]
fn verifier_edits_while_paused_apply_to_the_frozen_particles_and_step_with_the_new_rules() {
    let start = flat(3, 0.4);
    let host = MemoryHost::default();
    let mut app = headless(
        Box::new(host),
        Some((start.clone(), "start".to_owned())),
        vec![entry("six", flat(6, 0.2)), entry("one", flat(1, -0.5))],
    );
    for _ in 0..20 {
        app.update();
    }
    tap(&mut app, &[KeyCode::Space]);
    assert!(state(&app).paused);
    let frozen = state(&app).sim.particles().clone();
    let steps = state(&app).sim.step_count();

    // Three edits and cursor moves while paused: nothing moves.
    tap(&mut app, &[KeyCode::Equal]);
    tap(&mut app, &[KeyCode::ArrowRight, KeyCode::ArrowDown]);
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Minus]);
    tap(&mut app, &[KeyCode::Tab]);
    tap(&mut app, &[KeyCode::Minus]);
    assert_eq!(state(&app).sim.particles(), &frozen);
    assert_eq!(state(&app).sim.step_count(), steps);
    let tuned = state(&app).sim.rules().clone();
    assert_ne!(tuned, start);
    assert_eq!(tuned.matrix()[0], 0.5);
    assert_eq!(tuned.matrix()[4], 0.39);
    assert_eq!(tuned.params().r_repel, 20.0);
    assert!(drawn_text(&mut app).contains(&format!("PAUSED at step {steps}")));
    assert!(drawn_text(&mut app).contains("(edited)"));

    // `.` three times: the steps a twin with the tuned rules takes from the frozen state.
    let mut twin = gameofme_sim::Simulation::new(
        *state(&app).sim.world(),
        tuned.clone(),
        frozen.clone(),
        state(&app).sim.dt(),
    )
    .unwrap();
    for _ in 0..3 {
        tap(&mut app, &[KeyCode::Period]);
        twin.step();
    }
    assert_eq!(state(&app).sim.particles(), twin.particles());
    assert_eq!(state(&app).sim.step_count(), steps + 3);

    // Shift+R while paused: step 0 of the same seed, still paused, edits kept.
    tap(&mut app, &[KeyCode::ShiftRight, KeyCode::KeyR]);
    assert!(state(&app).paused);
    assert_eq!(state(&app).sim.step_count(), 0);
    assert_eq!(state(&app).sim.rules(), &tuned);
    let fresh = build_simulation_with_rules(&small(), SEED, &tuned).unwrap();
    assert_eq!(state(&app).sim.particles(), fresh.particles());
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(state(&app).sim.step_count(), 0);

    // A library switch while paused (twice: the edits are unsaved) stays paused at step 0.
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(controls(&app).status, UNSAVED_STATUS);
    assert_eq!(state(&app).sim.rules(), &tuned);
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(state(&app).sim.rules(), &flat(6, 0.2));
    assert!(state(&app).paused);
    assert_eq!(state(&app).sim.step_count(), 0);
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(state(&app).sim.step_count(), 0);
    assert!(drawn_text(&mut app).contains("PAUSED at step 0"));

    // R while paused: next seed, still paused. N while paused: new weights, still paused.
    tap(&mut app, &[KeyCode::KeyR]);
    assert_eq!(state(&app).seed, SEED + 1);
    assert!(state(&app).paused);
    tap(&mut app, &[KeyCode::KeyN]);
    assert!(state(&app).paused);
    assert_eq!(state(&app).sim.step_count(), 0);
    assert_ne!(state(&app).sim.rules(), &flat(6, 0.2));

    // Resume: one step per frame from here, no burst for the paused time.
    tap(&mut app, &[KeyCode::Space]);
    assert_eq!(state(&app).sim.step_count(), 0);
    for expected in 1..=5 {
        app.update();
        assert_eq!(state(&app).sim.step_count(), expected);
    }
}

// ---------------------------------------------------------------------------------------
// 5. the library directory
// ---------------------------------------------------------------------------------------

fn rule_file_text(name: &str, rules: &RuleSet) -> String {
    gameofme_rules::to_toml(&RuleFile {
        name: name.to_owned(),
        description: String::new(),
        rules: rules.clone(),
    })
}

fn run_setup(host: &dyn Host) -> crate::AppSetup {
    match setup_from_args(host) {
        Ok(Launch::Run(setup)) => *setup,
        other => panic!("expected a setup, got {other:?}"),
    }
}

#[test]
fn verifier_a_library_directory_with_bad_files_starts_with_the_good_ones() {
    let dir = scratch("library-mixed");
    let lib = dir.join("rules");
    std::fs::create_dir_all(&lib).unwrap();
    let one = RuleSet::new(1, vec![-0.75], default_params()).unwrap();
    let big = RuleSet::random(256, default_params(), &mut Rng::new(256)).unwrap();
    let six = RuleSet::random(6, default_params(), &mut Rng::new(6)).unwrap();
    std::fs::write(lib.join("b-one.toml"), rule_file_text("b-one", &one)).unwrap();
    std::fs::write(lib.join("c-big.toml"), rule_file_text("c-big", &big)).unwrap();
    std::fs::write(lib.join("a-six.toml"), rule_file_text("a-six", &six)).unwrap();
    std::fs::copy(workspace("rules/sample.toml"), lib.join("d-three.toml")).unwrap();
    // The bad ones.
    std::fs::write(lib.join("bad-syntax.toml"), "format = 1\nname = \n").unwrap();
    std::fs::write(lib.join("bad-empty.toml"), "").unwrap();
    std::fs::write(lib.join("bad-binary.toml"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    std::fs::write(
        lib.join("bad-weight.toml"),
        rule_file_text("bad-weight", &one).replace("-0.75", "7.5"),
    )
    .unwrap();
    std::fs::write(lib.join("bad-huge.toml"), vec![b'#'; 4 * 1024 * 1024 + 1]).unwrap();
    std::fs::write(
        lib.join("bad-colours.toml"),
        "format = 1\nname = \"bad-colours\"\nmatrix = []\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(lib.join("nowhere"), lib.join("bad-dangling.toml")).unwrap();
        std::os::unix::fs::symlink(lib.join("a-six.toml"), lib.join("e-link.toml")).unwrap();
    }
    // Left out without a word.
    std::fs::create_dir(lib.join("dir.toml")).unwrap();
    std::fs::write(lib.join(".hidden.toml"), rule_file_text("hidden", &one)).unwrap();
    std::fs::write(lib.join("notes.txt"), "notes").unwrap();

    let host = native(lib.clone(), dir.join("saved-rules"), &["7"]);
    let setup = run_setup(&host);
    let names: Vec<&str> = setup.library.iter().map(|e| e.name.as_str()).collect();
    let bad = if cfg!(unix) { 7 } else { 6 };
    let mut expected = vec!["a-six", "b-one", "c-big", "d-three"];
    if cfg!(unix) {
        expected.push("e-link");
    }
    assert_eq!(names, expected);
    assert_eq!(
        setup.status,
        format!("library: {} entries, {bad} skipped", expected.len())
    );
    assert_eq!(setup.warnings.len(), bad, "{:#?}", setup.warnings);
    for warning in &setup.warnings {
        assert_eq!(warning.lines().count(), 1, "{warning:?}");
        assert!(warning.starts_with("library entry skipped: "), "{warning}");
        assert!(warning.contains("bad-"), "{warning}");
        assert!(
            warning.len() < 600,
            "a {}-byte warning: {warning}",
            warning.len()
        );
    }

    // Walk every entry with `]`, round twice, with the cursor in the far corner each time.
    let library = setup.library.clone();
    let mut app = headless(Box::new(host), None, library.clone());
    for visit in 0..library.len() * 2 {
        // To the far corner of whatever matrix is shown.
        for _ in 0..3 {
            tap(&mut app, &[KeyCode::ArrowRight, KeyCode::ArrowDown]);
        }
        app.world_mut().resource_mut::<Controls>().cursor = {
            let last = state(&app).sim.rules().colours() - 1;
            Target::Weight {
                subject: last,
                other: last,
            }
        };
        tap(&mut app, &[KeyCode::BracketRight]);
        let entry = &library[visit % library.len()];
        let context = format!("visit {visit}: {}", entry.name);
        assert_eq!(state(&app).sim.rules(), &entry.rules, "{context}");
        assert_eq!(controls(&app).library_index, Some(visit % library.len()));
        assert_sound(state(&app), controls(&app), &context);
        let colours = entry.rules.colours();
        let last = colours - 1;
        // The cursor was in the far corner of the entry before; it is inside this one.
        match controls(&app).cursor {
            Target::Weight { subject, other } => {
                assert!(subject <= last && other <= last, "{context}")
            }
            other => panic!("{context}: cursor {other:?}"),
        }
        let shown = drawn_text(&mut app);
        assert!(
            shown.starts_with(&format!("rules: {}     seed 7\n", entry.name)),
            "{shown}"
        );
        assert_eq!(shown.lines().count(), 12 + colours.min(8), "{context}");
        assert!(!shown.contains("outside the matrix"), "{context}: {shown}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn verifier_a_library_with_no_files_or_no_directory_leaves_a_working_app() {
    let dir = scratch("library-empty");
    let lib = dir.join("rules");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("notes.txt"), "not a rule file").unwrap();

    for (library_dir, status) in [
        (lib.clone(), "library: 0 entries".to_owned()),
        (
            dir.join("missing"),
            format!("no library: {}/ not found", dir.join("missing").display()),
        ),
    ] {
        let host = native(library_dir, dir.join("saved-rules"), &[]);
        let setup = run_setup(&host);
        assert_eq!(setup.status, status);
        assert!(setup.library.is_empty());
        assert!(setup.warnings.is_empty());

        let mut app = headless(Box::new(host), None, setup.library);
        let before = state(&app).sim.rules().clone();
        for key in [KeyCode::BracketRight, KeyCode::BracketLeft] {
            tap(&mut app, &[key]);
            assert_eq!(controls(&app).status, "the library is empty");
            assert_eq!(state(&app).sim.rules(), &before);
            assert_eq!(state(&app).rules, None);
            assert_eq!(state(&app).generation, 0);
        }
        // Everything else still works.
        tap(&mut app, &[KeyCode::Equal]);
        assert_ne!(state(&app).sim.rules(), &before);
        tap(&mut app, &[KeyCode::KeyS]);
        assert!(controls(&app).status.starts_with("saved "));
        std::fs::remove_dir_all(dir.join("saved-rules")).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn verifier_switching_from_six_colours_to_fewer_brings_the_cursor_and_the_parked_place_in() {
    let library = vec![
        entry("a-six", flat(6, 0.1)),
        entry("b-three", flat(3, 0.2)),
        entry("c-one", flat(1, 0.3)),
        entry("d-big", flat(256, 0.05)),
    ];
    let mut app = headless(Box::new(MemoryHost::default()), None, library);
    // Unpinned six colours: go to (5, 5), then on to the three-colour entry.
    for _ in 0..9 {
        tap(&mut app, &[KeyCode::ArrowRight, KeyCode::ArrowDown]);
    }
    assert_eq!(
        controls(&app).cursor,
        Target::Weight {
            subject: 5,
            other: 5
        }
    );
    tap(&mut app, &[KeyCode::BracketRight]);
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(state(&app).sim.rules().colours(), 3);
    assert_eq!(
        controls(&app).cursor,
        Target::Weight {
            subject: 2,
            other: 2
        }
    );
    let shown = drawn_text(&mut app);
    assert!(
        shown.contains("selected: force on colour 2 from colour 2 = 0.2\n"),
        "{shown}"
    );
    // A nudge there edits the cell under the highlight and nothing else.
    tap(&mut app, &[KeyCode::Equal]);
    let matrix = state(&app).sim.rules().matrix().to_vec();
    assert_eq!(matrix[8], 0.3);
    assert!(matrix[..8].iter().all(|w| *w == 0.2));

    // Park the cursor in the matrix, go to the parameters, then down to one colour.
    tap(&mut app, &[KeyCode::Tab]);
    tap(&mut app, &[KeyCode::BracketRight]);
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(state(&app).sim.rules().colours(), 1);
    assert!(matches!(controls(&app).cursor, Target::Param(_)));
    tap(&mut app, &[KeyCode::Tab]);
    assert_eq!(
        controls(&app).cursor,
        Target::Weight {
            subject: 0,
            other: 0
        }
    );
    // One colour: the arrows have nowhere to go, the nudge still works, and so does N.
    tap(&mut app, &[KeyCode::ArrowRight, KeyCode::ArrowDown]);
    assert_eq!(
        controls(&app).cursor,
        Target::Weight {
            subject: 0,
            other: 0
        }
    );
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Equal]);
    assert_eq!(state(&app).sim.rules().matrix(), &[0.31]);
    assert_eq!(drawn_text(&mut app).lines().count(), 13);
    tap(&mut app, &[KeyCode::KeyN]);
    tap(&mut app, &[KeyCode::KeyN]);
    assert_eq!(state(&app).sim.rules().colours(), 1);
    assert_ne!(state(&app).sim.rules().matrix(), &[0.31]);

    // Up to 256 colours and into the far corner, then back to six: clamped again.
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(state(&app).sim.rules().colours(), 256);
    for _ in 0..300 {
        tap(&mut app, &[KeyCode::ArrowRight, KeyCode::ArrowDown]);
    }
    assert_eq!(
        controls(&app).cursor,
        Target::Weight {
            subject: 255,
            other: 255
        }
    );
    let shown = drawn_text(&mut app);
    assert!(shown.contains("selected: force on colour 255 from colour 255 = 0.05\n"));
    assert_eq!(shown.lines().count(), 20);
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(state(&app).sim.rules().colours(), 6);
    assert_eq!(
        controls(&app).cursor,
        Target::Weight {
            subject: 5,
            other: 5
        }
    );
    assert_sound(state(&app), controls(&app), "back at six colours");
}

#[test]
fn verifier_a_256_colour_rule_set_can_be_edited_and_saved_natively_and_loads_back() {
    let dir = scratch("save-256");
    let save_dir = dir.join("saved-rules");
    let big = RuleSet::random(256, default_params(), &mut Rng::new(256)).unwrap();
    let host = native(dir.join("no-library"), save_dir.clone(), &[]);
    let mut app = headless(
        Box::new(host),
        Some((big.clone(), "big".to_owned())),
        Vec::new(),
    );

    let start = Instant::now();
    tap(&mut app, &[KeyCode::Equal]);
    let nudge_frame = start.elapsed();
    let start = Instant::now();
    tap(&mut app, &[KeyCode::KeyS]);
    let first_save = start.elapsed();
    let path = save_dir.join("big-001.toml");
    assert_eq!(controls(&app).status, format!("saved {}", path.display()));
    let size = std::fs::metadata(&path).unwrap().len();
    assert!(size < gameofme_rules::MAX_FILE_BYTES, "{size} bytes");
    assert_eq!(
        &gameofme_rules::load(&path).unwrap().rules,
        state(&app).sim.rules()
    );

    // Ten more saves, each after an edit: how long the frame of the eleventh `S` takes
    // shows what a taken number costs.
    for _ in 0..10 {
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Equal]);
        tap(&mut app, &[KeyCode::KeyS]);
    }
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Equal]);
    let start = Instant::now();
    tap(&mut app, &[KeyCode::KeyS]);
    let twelfth_save = start.elapsed();
    assert_eq!(std::fs::read_dir(&save_dir).unwrap().count(), 12);
    println!(
        "verifier: 256 colours ({size} bytes a file): nudge frame {nudge_frame:?}, first S \
         frame {first_save:?}, twelfth S frame {twelfth_save:?}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------------------------------
// 6. the panel and an odd rule-set name
// ---------------------------------------------------------------------------------------

/// Design 1.10: "Only ASCII is used", and the layout has one first line. The name on that
/// line comes from the `--rules` file stem, which the panel shows as it is.
#[test]
fn verifier_the_panel_stays_ascii_and_keeps_its_lines_whatever_the_rule_file_is_called() {
    let dir = scratch("panel-names");
    let host = native(dir.join("no-library"), dir.join("saved-rules"), &[]);
    let mut problems = Vec::new();
    for file_name in [
        "caf\u{e9}.toml",
        "\u{89c4}\u{5219}.toml",
        "two\nlines.toml",
        "tab\there.toml",
    ] {
        let source = dir.join(file_name);
        std::fs::copy(workspace("rules/sample.toml"), &source).unwrap();
        let (rules, name) = host.load_rules(source.to_str().unwrap()).unwrap();
        let sim = build_simulation_with_rules(&small(), SEED, &rules).unwrap();
        let state = SimState {
            sim,
            seed: SEED,
            config: small(),
            rules: Some(rules),
            paused: false,
            generation: 0,
        };
        let controls = Controls::new(SEED, Some(name), Vec::new(), "library: test".to_owned());
        assert!(matches!(&controls.origin, Origin::Named { .. }));
        let text = text_of(&panel_model(&state, &controls));
        if !text.is_ascii() {
            problems.push(format!("{file_name:?}: the panel text is not ASCII"));
        }
        if text.lines().count() != 15 {
            problems.push(format!(
                "{file_name:?}: {} lines where three colours take 15",
                text.lines().count()
            ));
        }
        if text.contains('\t') {
            problems.push(format!("{file_name:?}: a tab character in the panel text"));
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

// ---------------------------------------------------------------------------------------
// 7. end to end: the whole game, tuned by keys, saved natively for the runner binary
// ---------------------------------------------------------------------------------------

/// Leaves `target/verifier-m6/e2e/saved-rules/random-7-001.toml` behind on purpose: the
/// verifier then runs `gameofme-run` on it from the shell.
#[test]
fn verifier_e2e_a_rule_set_tuned_by_keys_in_the_whole_game_is_saved_for_the_runner() {
    let dir = scratch("e2e");
    let save_dir = dir.join("saved-rules");
    let host = native(workspace("rules"), save_dir.clone(), &["7"]);
    let setup = run_setup(&host);
    assert_eq!(setup.status, "library: 11 entries");

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseScroll>()
        .insert_resource(Assets::<Mesh>::default())
        .insert_resource(Assets::<ColorMaterial>::default())
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_micros(
            16_667,
        )));
    app.world_mut().spawn((Window::default(), PrimaryWindow));
    add_game(&mut app, setup, Box::new(host));
    app.update();
    let random = state(&app).sim.rules().clone();
    assert_eq!(state(&app).sim.particles().len(), 1000);

    // Tune by hand, with the simulation running between presses.
    let presses: [&[KeyCode]; 12] = [
        &[KeyCode::Equal],
        &[KeyCode::Equal],
        &[KeyCode::Equal],
        &[KeyCode::ArrowRight],
        &[KeyCode::Minus],
        &[KeyCode::ArrowDown],
        &[KeyCode::ShiftLeft, KeyCode::Equal],
        &[KeyCode::Tab],
        &[KeyCode::ArrowDown],
        &[KeyCode::ArrowDown],
        &[KeyCode::ArrowDown],
        &[KeyCode::Minus],
    ];
    for pressed in presses {
        tap(&mut app, pressed);
        for _ in 0..5 {
            app.update();
        }
    }
    let tuned = state(&app).sim.rules().clone();
    assert_ne!(tuned, random);
    assert_eq!(tuned.params().force_strength, 90.0);
    let changed = tuned
        .matrix()
        .iter()
        .zip(random.matrix())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 3);
    assert!(state(&app).sim.step_count() > 50);

    tap(&mut app, &[KeyCode::KeyS]);
    let path = save_dir.join("random-7-001.toml");
    assert_eq!(controls(&app).status, format!("saved {}", path.display()));
    let file = gameofme_rules::load(&path).unwrap();
    assert_eq!(file.rules, tuned);
    assert_eq!(file.name, "random-7-001");
    assert_eq!(
        file.description,
        "Saved from the gameofme app. Started from random weights (rule seed 7), then edited \
         by hand. App seed 7."
    );
    // The same file given back with `--rules` starts the app on the tuned rules.
    let again = native(
        workspace("rules"),
        save_dir.clone(),
        &["7", "--rules", path.to_str().unwrap()],
    );
    let setup = run_setup(&again);
    assert_eq!(setup.rules, Some((tuned, "random-7-001".to_owned())));
}
