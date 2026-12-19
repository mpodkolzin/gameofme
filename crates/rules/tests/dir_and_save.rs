//! `load_dir`, `render_numbered` and `save_numbered`, through the public API.
//!
//! Every test that creates a file works in its own directory under Cargo's scratch directory
//! for integration tests (inside `target/`), and removes it when it ends.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gameofme_rules::{RuleFileError, load, load_dir, parse, render_numbered, save_numbered};
use gameofme_sim::{Params, Rng, RuleSet};

const SAMPLE: &str = include_str!("../../../rules/sample.toml");

/// The four bases the design names as bad: empty, upper case, a path separator, a dot.
const BAD_BASES: [&str; 4] = ["", "A", "a/b", "a.b"];

/// A directory path of this test's own, removed with everything in it when the guard is
/// dropped. `new` makes sure the path is free but does not create the directory, so a test
/// can check whether the code under test creates it.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(name: &str) -> ScratchDir {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dir_and_save-{name}"));
        let _ = fs::remove_dir_all(&path);
        assert!(!path.exists(), "{} could not be cleared", path.display());
        ScratchDir(path)
    }

    fn created(name: &str) -> ScratchDir {
        let dir = ScratchDir::new(name);
        fs::create_dir_all(&dir.0).unwrap();
        dir
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// The names in the directory, sorted.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file_name(path: &Path) -> &str {
    path.file_name().unwrap().to_str().unwrap()
}

/// Every weight and parameter as bits, so `0.0` and `-0.0` are told apart.
fn bits(rules: &RuleSet) -> Vec<u32> {
    let params = rules.params();
    rules
        .matrix()
        .iter()
        .copied()
        .chain([
            params.r_repel,
            params.r_peak,
            params.r_attract,
            params.force_strength,
            params.friction,
            params.max_speed,
        ])
        .map(f32::to_bits)
        .collect()
}

fn assert_same_bits(found: &RuleSet, expected: &RuleSet) {
    assert_eq!(found.colours(), expected.colours());
    assert_eq!(bits(found), bits(expected));
}

fn six_colours() -> RuleSet {
    RuleSet::random(6, Params::default(), &mut Rng::new(42)).unwrap()
}

/// One colour, with a negative zero weight and parameters that are not short decimals.
fn one_colour() -> RuleSet {
    let params = Params {
        r_repel: 0.0,
        r_peak: 1.0 / 3.0,
        r_attract: 75.3,
        force_strength: 66.0,
        friction: 0.15,
        max_speed: 1.0e9,
    };
    RuleSet::new(1, vec![-0.0], params).unwrap()
}

// ---------------------------------------------------------------------------------------
// load_dir
// ---------------------------------------------------------------------------------------

#[test]
fn load_dir_on_the_library_gives_twelve_files_in_name_order() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules");
    let found = load_dir(&dir).unwrap();

    let names: Vec<&str> = found.iter().map(|(path, _)| file_name(path)).collect();
    assert_eq!(
        names,
        [
            "archipelago.toml",
            "boil.toml",
            "chain.toml",
            "chasers.toml",
            "continents.toml",
            "cycle.toml",
            "drifters.toml",
            "droplets.toml",
            "frost.toml",
            "herds.toml",
            "hot-gas.toml",
            "sample.toml",
        ]
    );
    for (path, loaded) in &found {
        assert_eq!(path.parent(), Some(dir.as_path()));
        let file = loaded
            .as_ref()
            .unwrap_or_else(|error| panic!("{}", error.one_line(path)));
        // Each entry is what `load` gives for its path.
        assert_eq!(*file, load(path).unwrap());
        assert_eq!(
            Some(file.name.as_str()),
            path.file_stem().and_then(|s| s.to_str())
        );
    }
    assert_eq!(found[11].1.as_ref().unwrap().rules.colours(), 3);
}

#[test]
fn load_dir_keeps_only_visible_toml_files_and_reports_a_bad_one() {
    let dir = ScratchDir::created("mix");
    let bad = SAMPLE.replacen("[ 0.4,", "[ 1.5,", 1);
    assert_ne!(bad, SAMPLE);
    fs::write(dir.path().join("good.toml"), SAMPLE).unwrap();
    fs::write(dir.path().join("bad.toml"), &bad).unwrap();
    fs::write(dir.path().join(".hidden.toml"), SAMPLE).unwrap();
    // A second spelling of the extension. Its stem differs from every other file's, so the
    // test means the same on a file system that ignores case.
    fs::write(dir.path().join("upper.TOML"), SAMPLE).unwrap();
    fs::create_dir(dir.path().join("x.toml")).unwrap();
    // A rule file inside the subdirectory: nothing below the directory is searched.
    fs::write(dir.path().join("x.toml").join("inner.toml"), SAMPLE).unwrap();
    fs::write(dir.path().join("notes.txt"), SAMPLE).unwrap();
    fs::write(dir.path().join("toml"), SAMPLE).unwrap();

    let found = load_dir(dir.path()).unwrap();

    let paths: Vec<PathBuf> = found.iter().map(|(path, _)| path.clone()).collect();
    assert_eq!(
        paths,
        [dir.path().join("bad.toml"), dir.path().join("good.toml")]
    );
    match &found[0].1 {
        Err(RuleFileError::Invalid(error)) => {
            let message = error.to_string();
            assert!(message.contains("row 0, column 0"), "{message}");
            assert!(message.contains("1.5"), "{message}");
        }
        other => panic!("expected a rejected weight, found {other:?}"),
    }
    assert_eq!(*found[1].1.as_ref().unwrap(), parse(SAMPLE).unwrap());
}

#[test]
fn load_dir_on_an_empty_directory_is_an_empty_list() {
    let dir = ScratchDir::created("empty");
    assert!(load_dir(dir.path()).unwrap().is_empty());
}

#[test]
fn load_dir_on_a_missing_directory_is_an_error() {
    let dir = ScratchDir::new("missing");
    let error = load_dir(dir.path()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

#[test]
fn load_dir_on_a_file_is_an_error() {
    let dir = ScratchDir::created("not-a-dir");
    let file = dir.path().join("sample.toml");
    fs::write(&file, SAMPLE).unwrap();
    assert!(load_dir(&file).is_err());
}

// ---------------------------------------------------------------------------------------
// render_numbered
// ---------------------------------------------------------------------------------------

#[test]
fn render_numbered_names_the_file_and_round_trips() {
    let rules = six_colours();
    let description = "Saved by a test.\nSecond line with \"quotes\" and a \\ backslash.";

    let (name, text) = render_numbered("herds", 7, description, &rules).unwrap();

    assert_eq!(name, "herds-007.toml");
    let file = parse(&text).unwrap();
    assert_eq!(file.name, "herds-007");
    assert_eq!(file.description, description);
    assert_same_bits(&file.rules, &rules);
    // The same arguments give the same text.
    assert_eq!(
        render_numbered("herds", 7, description, &rules).unwrap(),
        (name, text)
    );
    // It takes no directory and creates no file; the one place a careless version could
    // write is the working directory.
    assert!(!Path::new("herds-007.toml").exists());
    assert!(!Path::new("herds-007").exists());
}

#[test]
fn render_numbered_pads_the_number_to_three_digits() {
    let rules = six_colours();
    for (number, expected) in [
        (1, "a-001.toml"),
        (42, "a-042.toml"),
        (100, "a-100.toml"),
        (999, "a-999.toml"),
    ] {
        let (name, text) = render_numbered("a", number, "", &rules).unwrap();
        assert_eq!(name, expected);
        assert_eq!(
            format!("{}.toml", parse(&text).unwrap().name),
            expected,
            "number {number}"
        );
    }
    let (name, _) = render_numbered("random-7", 2, "", &rules).unwrap();
    assert_eq!(name, "random-7-002.toml");
    let (name, _) = render_numbered("-", 1, "", &rules).unwrap();
    assert_eq!(name, "--001.toml");
}

#[test]
fn render_numbered_rejects_numbers_outside_1_to_999() {
    let rules = six_colours();
    for number in [0, 1000, u32::MAX] {
        let error = render_numbered("herds", number, "", &rules).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "number {number}");
        let message = error.to_string();
        assert!(message.contains(&number.to_string()), "{message}");
    }
}

#[test]
fn render_numbered_rejects_bad_bases() {
    let rules = six_colours();
    let more = [
        "a b",
        "a_b",
        "é",
        "a\\b",
        "..",
        "a\n",
        "herds.toml",
        "a\0",
        "Herds",
    ];
    for base in BAD_BASES.iter().chain(&more) {
        let error = render_numbered(base, 1, "", &rules).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "base {base:?}");
    }
    // The bad base is reported even when the number is bad too.
    let error = render_numbered("A", 0, "", &rules).unwrap_err();
    assert!(error.to_string().contains("base"), "{error}");
}

// ---------------------------------------------------------------------------------------
// save_numbered
// ---------------------------------------------------------------------------------------

#[test]
fn save_numbered_counts_up_and_leaves_the_first_file_alone() {
    let dir = ScratchDir::created("twice");
    let first_rules = six_colours();
    let second_rules = RuleSet::random(6, Params::default(), &mut Rng::new(43)).unwrap();
    assert_ne!(first_rules, second_rules);

    let first = save_numbered(dir.path(), "herds", "one", &first_rules).unwrap();
    assert_eq!(first, dir.path().join("herds-001.toml"));
    let first_bytes = fs::read(&first).unwrap();
    assert_eq!(
        first_bytes,
        render_numbered("herds", 1, "one", &first_rules)
            .unwrap()
            .1
            .into_bytes()
    );

    let second = save_numbered(dir.path(), "herds", "two", &second_rules).unwrap();
    assert_eq!(second, dir.path().join("herds-002.toml"));
    assert_eq!(
        fs::read(&second).unwrap(),
        render_numbered("herds", 2, "two", &second_rules)
            .unwrap()
            .1
            .into_bytes()
    );

    assert_eq!(fs::read(&first).unwrap(), first_bytes);
    assert_eq!(dir.names(), ["herds-001.toml", "herds-002.toml"]);
}

#[test]
fn save_numbered_creates_the_directory_and_its_parents() {
    let dir = ScratchDir::new("nested");
    let target = dir.path().join("a").join("saved-rules");

    let path = save_numbered(&target, "random-7", "", &six_colours()).unwrap();

    assert_eq!(path, target.join("random-7-001.toml"));
    assert!(path.is_file());
}

#[test]
fn save_numbered_takes_the_first_free_number_and_numbers_each_base_apart() {
    let dir = ScratchDir::created("gaps");
    let rules = six_colours();
    fs::write(dir.path().join("herds-001.toml"), b"kept").unwrap();
    // A taken name is skipped whatever holds it.
    fs::create_dir(dir.path().join("herds-002.toml")).unwrap();
    fs::write(dir.path().join("herds-004.toml"), b"kept").unwrap();

    let third = save_numbered(dir.path(), "herds", "", &rules).unwrap();
    assert_eq!(file_name(&third), "herds-003.toml");
    let fifth = save_numbered(dir.path(), "herds", "", &rules).unwrap();
    assert_eq!(file_name(&fifth), "herds-005.toml");
    let other = save_numbered(dir.path(), "boil", "", &rules).unwrap();
    assert_eq!(file_name(&other), "boil-001.toml");

    assert_eq!(
        fs::read(dir.path().join("herds-001.toml")).unwrap(),
        b"kept"
    );
    assert_eq!(
        fs::read(dir.path().join("herds-004.toml")).unwrap(),
        b"kept"
    );
    assert!(dir.path().join("herds-002.toml").is_dir());
    assert_eq!(dir.names().len(), 6);
}

#[test]
fn a_saved_file_is_named_by_its_stem_and_loads_back_bit_for_bit() {
    let dir = ScratchDir::created("round-trip");
    let cases = [
        ("one", one_colour()),
        ("six", six_colours()),
        (
            "max",
            RuleSet::random(RuleSet::MAX_COLOURS, Params::default(), &mut Rng::new(256)).unwrap(),
        ),
    ];
    assert_eq!(cases[0].1.colours(), 1);
    assert_eq!(cases[2].1.colours(), 256);
    // The one-colour case really holds a negative zero, which `==` would not tell from zero.
    assert_eq!(cases[0].1.matrix()[0].to_bits(), (-0.0f32).to_bits());

    for (base, rules) in &cases {
        let description = format!("Round trip of {base}.");
        let path = save_numbered(dir.path(), base, &description, rules).unwrap();

        let file = load(&path).unwrap();
        assert_eq!(
            Some(file.name.as_str()),
            path.file_stem().and_then(|s| s.to_str())
        );
        assert_eq!(file.name, format!("{base}-001"));
        assert_eq!(file.description, description);
        assert_same_bits(&file.rules, rules);
    }

    // And the directory of saves reads as a library.
    let listed = load_dir(dir.path()).unwrap();
    let names: Vec<&str> = listed.iter().map(|(path, _)| file_name(path)).collect();
    assert_eq!(names, ["max-001.toml", "one-001.toml", "six-001.toml"]);
    assert!(listed.iter().all(|(_, loaded)| loaded.is_ok()));
}

#[test]
fn save_numbered_with_a_bad_base_creates_nothing() {
    let rules = six_colours();
    for (index, base) in BAD_BASES.iter().enumerate() {
        // Missing directory: it must stay missing.
        let missing = ScratchDir::new(&format!("bad-base-missing-{index}"));
        let error = save_numbered(missing.path(), base, "", &rules).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "base {base:?}");
        assert!(
            !missing.path().exists(),
            "base {base:?} created the directory"
        );

        // Existing directory: it must stay empty.
        let present = ScratchDir::created(&format!("bad-base-present-{index}"));
        let error = save_numbered(present.path(), base, "", &rules).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "base {base:?}");
        assert!(present.names().is_empty(), "base {base:?} created a file");
    }
}

#[test]
fn save_numbered_with_every_number_taken_is_an_error_and_writes_nothing() {
    let dir = ScratchDir::created("full");
    let rules = one_colour();
    for number in 1..=999 {
        fs::write(
            dir.path().join(format!("full-{number:03}.toml")),
            number.to_string(),
        )
        .unwrap();
    }

    let error = save_numbered(dir.path(), "full", "", &rules).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    let message = error.to_string();
    assert!(message.contains("full-001.toml"), "{message}");
    assert!(message.contains("full-999.toml"), "{message}");
    let names = dir.names();
    assert_eq!(names.len(), 999);
    for number in [1, 2, 500, 998, 999] {
        let name = format!("full-{number:03}.toml");
        assert!(names.contains(&name));
        assert_eq!(
            fs::read_to_string(dir.path().join(&name)).unwrap(),
            number.to_string()
        );
    }
    // Another base in the same directory is not affected.
    let path = save_numbered(dir.path(), "other", "", &rules).unwrap();
    assert_eq!(file_name(&path), "other-001.toml");
}

#[test]
fn save_numbered_into_a_path_that_is_a_file_is_an_error() {
    let dir = ScratchDir::created("dir-is-file");
    let blocker = dir.path().join("saved-rules");
    fs::write(&blocker, b"not a directory").unwrap();

    assert!(save_numbered(&blocker, "herds", "", &six_colours()).is_err());

    assert_eq!(fs::read(&blocker).unwrap(), b"not a directory");
    assert_eq!(dir.names(), ["saved-rules"]);
}

/// `save_numbered` looks for a free name without rendering, so the name it looks for must be
/// the one `render_numbered` gives: with every lower number taken, the file lands on exactly
/// that name with exactly that text.
#[test]
fn save_numbered_uses_the_name_and_text_render_numbered_gives_for_the_number() {
    let rules = six_colours();
    for number in [1_u32, 2, 9, 10, 99, 100, 999] {
        let dir = ScratchDir::created(&format!("same-name-{number}"));
        for taken in 1..number {
            fs::write(dir.path().join(format!("pin-{taken:03}.toml")), "").unwrap();
        }
        let (expected_name, expected_text) =
            render_numbered("pin", number, "pinned", &rules).unwrap();
        let path = save_numbered(dir.path(), "pin", "pinned", &rules).unwrap();
        assert_eq!(file_name(&path), expected_name, "number {number}");
        assert_eq!(path, dir.path().join(&expected_name));
        assert_eq!(fs::read_to_string(&path).unwrap(), expected_text);
        assert_eq!(dir.names().len(), number as usize, "one new file");
        // The taken names were left as they were: empty.
        for taken in 1..number {
            let earlier = dir.path().join(format!("pin-{taken:03}.toml"));
            assert_eq!(fs::read(earlier).unwrap(), b"", "number {number}");
        }
    }
}

/// A taken name is passed over whatever holds it, including a link that points nowhere,
/// which `Path::exists` would call free.
#[cfg(unix)]
#[test]
fn save_numbered_passes_over_a_directory_and_a_dangling_link() {
    let dir = ScratchDir::created("taken-by-anything");
    fs::write(dir.path().join("odd-001.toml"), "a file").unwrap();
    fs::create_dir(dir.path().join("odd-002.toml")).unwrap();
    let nowhere = dir.path().join("no-such-target");
    std::os::unix::fs::symlink(&nowhere, dir.path().join("odd-003.toml")).unwrap();
    let elsewhere = dir.path().join("target.txt");
    fs::write(&elsewhere, "linked to").unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.path().join("odd-004.toml")).unwrap();

    let rules = one_colour();
    let path = save_numbered(dir.path(), "odd", "", &rules).unwrap();
    assert_eq!(file_name(&path), "odd-005.toml");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        render_numbered("odd", 5, "", &rules).unwrap().1
    );
    // Nothing was written through either link, and nothing else changed.
    assert!(!nowhere.exists());
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "linked to");
    assert_eq!(
        fs::read_to_string(dir.path().join("odd-001.toml")).unwrap(),
        "a file"
    );
    assert!(dir.path().join("odd-002.toml").is_dir());
}

/// The search for a free name renders nothing for a taken one: with 998 names taken, a
/// 64-colour save costs about what the first one does, not 998 times as much.
#[test]
fn save_numbered_does_not_render_for_the_names_already_taken() {
    let rules = RuleSet::random(64, Params::default(), &mut Rng::new(3)).unwrap();
    let dir = ScratchDir::created("many-taken");
    let started = std::time::Instant::now();
    let first = save_numbered(dir.path(), "big", "", &rules).unwrap();
    let one_save = started.elapsed();
    assert_eq!(file_name(&first), "big-001.toml");
    for taken in 2..=998 {
        fs::write(dir.path().join(format!("big-{taken:03}.toml")), "").unwrap();
    }
    let started = std::time::Instant::now();
    let last = save_numbered(dir.path(), "big", "", &rules).unwrap();
    let late_save = started.elapsed();
    assert_eq!(file_name(&last), "big-999.toml");
    assert_eq!(
        fs::read_to_string(&last).unwrap(),
        render_numbered("big", 999, "", &rules).unwrap().1
    );
    // Rendering per taken name would be about 500 times one save; 50 leaves room for a
    // slow disk and a busy machine.
    assert!(
        late_save < one_save * 50 + std::time::Duration::from_millis(250),
        "first save {one_save:?}, save with 998 names taken {late_save:?}"
    );
}
