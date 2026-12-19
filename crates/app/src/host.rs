//! The platform seam: everything the app asks of the machine it runs on.
//!
//! A desktop and a browser differ in where start-up input comes from and in what a `--rules`
//! value can name. Those differences sit behind the [`Host`] trait, so the rest of the app
//! never touches a file, a path or an argument list. [`NativeHost`] is the desktop side; the
//! test-only `MemoryHost` has no files and behaves like a page would.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use gameofme_rules::RuleFile;
use gameofme_sim::RuleSet;

/// One library entry as the host found it: a name and what loading it gave. The error is one
/// line, ready for a log.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryFile {
    pub name: String,
    pub file: Result<RuleFile, String>,
}

/// Everything the app asks of the machine it runs on. Errors are one line, no `error: ` prefix.
pub trait Host: Send + Sync + 'static {
    /// The start-up arguments after the program name, in command-line form.
    fn args(&self) -> Result<Vec<String>, String>;
    /// The rule set a `--rules VALUE` names here, and the name to show for it.
    fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String>;
    /// The rule library, in display order. `Err` when there is no library at all.
    fn library(&self) -> Result<Vec<LibraryFile>, String>;
    /// Keeps `rules` somewhere the user can get at, never replacing an earlier save, and
    /// returns a label for the status line.
    fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String>;
}

/// The host the app runs on, for systems that need it.
#[derive(Resource)]
pub struct HostRes(pub Box<dyn Host>);

/// The desktop: arguments from the command line, rule sets from files, the library from a
/// directory and saves into another. Both directories are relative to the working directory
/// unless given otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeHost {
    /// The rule library: every rule file directly inside it.
    pub library_dir: PathBuf,
    /// Where saves go. Created by the first save.
    pub save_dir: PathBuf,
}

impl Default for NativeHost {
    /// `rules` and `saved-rules`.
    fn default() -> Self {
        NativeHost {
            library_dir: PathBuf::from("rules"),
            save_dir: PathBuf::from("saved-rules"),
        }
    }
}

impl Host for NativeHost {
    fn args(&self) -> Result<Vec<String>, String> {
        utf8_args(std::env::args_os().skip(1))
    }

    /// `value` is the path of a rule file; the name is the file's stem.
    fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
        let path = Path::new(value);
        let rules = load_rules(path)?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(value)
            .to_owned();
        Ok((rules, name))
    }

    /// Every rule file in `library_dir`, in file-name order, each named by its stem. A file
    /// that does not load is an entry with an error; a directory that cannot be listed is
    /// `Err`.
    fn library(&self) -> Result<Vec<LibraryFile>, String> {
        let dir = self.library_dir.display();
        let files = gameofme_rules::load_dir(&self.library_dir).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                format!("{dir}/ not found")
            } else {
                format!("cannot read {dir}/: {error}").replace(['\n', '\r'], " ")
            }
        })?;
        Ok(files
            .into_iter()
            .map(|(path, loaded)| LibraryFile {
                name: path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                file: loaded.map_err(|error| error.one_line(&path)),
            })
            .collect())
    }

    /// Writes the first free `save_dir/<base>-NNN.toml`; the label is that path as text.
    fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String> {
        gameofme_rules::save_numbered(&self.save_dir, base, description, rules)
            .map(|path| path.display().to_string())
            .map_err(|error| {
                format!("{}/: {error}", self.save_dir.display()).replace(['\n', '\r'], " ")
            })
    }
}

/// Loads the rule set from a rule file. The error is one line that names the path, without
/// the `error: ` prefix.
pub fn load_rules(path: &Path) -> Result<RuleSet, String> {
    gameofme_rules::load(path)
        .map(|file| file.rules)
        .map_err(|error| error.one_line(path))
}

/// The arguments as text, or one line naming the first that is not valid UTF-8 by its
/// position, counted from 1 after the program name.
pub fn utf8_args(args: impl Iterator<Item = OsString>) -> Result<Vec<String>, String> {
    args.enumerate()
        .map(|(index, arg)| {
            arg.into_string().map_err(|_| {
                format!(
                    "argument {} is not valid UTF-8 ({})",
                    index + 1,
                    crate::USAGE
                )
            })
        })
        .collect()
}

/// A host with no files, shaped like a browser page: it holds its arguments and a library of
/// `(name, TOML text)` pairs, a `--rules` value names a library entry, and saves are kept in
/// memory as `(file name, TOML text)` pairs under labels like `memory:herds-001.toml`.
///
/// A clone shares the saves, so a test can keep one and hand the other to the app.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub struct MemoryHost {
    pub args: Vec<String>,
    pub library: Vec<(String, String)>,
    pub saves: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    /// Makes every save fail, as a full disk or a refused download would.
    pub fail_saves: bool,
}

#[cfg(test)]
impl MemoryHost {
    /// The saves so far, oldest first.
    pub fn saved(&self) -> Vec<(String, String)> {
        self.saves.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl Host for MemoryHost {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(self.args.clone())
    }

    fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
        let (name, text) = self
            .library
            .iter()
            .find(|(name, _)| name == value)
            .ok_or_else(|| format!("no library entry named {value}"))?;
        let file = gameofme_rules::parse(text).map_err(|error| error.one_line(Path::new(name)))?;
        Ok((file.rules, name.clone()))
    }

    fn library(&self) -> Result<Vec<LibraryFile>, String> {
        Ok(self
            .library
            .iter()
            .map(|(name, text)| LibraryFile {
                name: name.clone(),
                file: gameofme_rules::parse(text).map_err(|error| error.one_line(Path::new(name))),
            })
            .collect())
    }

    fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String> {
        if self.fail_saves {
            return Err("this host cannot save".into());
        }
        let mut saves = self.saves.lock().unwrap();
        for number in 1..=999 {
            let (file_name, text) =
                gameofme_rules::render_numbered(base, number, description, rules)
                    .map_err(|error| error.to_string())?;
            if saves.iter().all(|(taken, _)| *taken != file_name) {
                let label = format!("memory:{file_name}");
                saves.push((file_name, text));
                return Ok(label);
            }
        }
        Err(format!(
            "every name from {base}-001.toml to {base}-999.toml is taken"
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A path from the workspace root, wherever the tests are run from.
    fn workspace(path: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path)
    }

    fn library_text(name: &str) -> (String, String) {
        let text = std::fs::read_to_string(workspace(&format!("rules/{name}.toml"))).unwrap();
        (name.to_owned(), text)
    }

    const SAMPLE_MATRIX: [f32; 9] = [0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4];

    #[test]
    fn the_sample_file_loads_its_three_colour_matrix() {
        let rules = load_rules(&workspace("rules/sample.toml")).unwrap();
        assert_eq!(rules.colours(), 3);
        assert_eq!(rules.matrix(), &SAMPLE_MATRIX);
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

    #[test]
    fn native_host_loads_a_path_and_names_it_by_its_stem() {
        let path = workspace("rules/sample.toml");
        let (rules, name) = NativeHost::default()
            .load_rules(path.to_str().unwrap())
            .unwrap();
        assert_eq!(name, "sample");
        assert_eq!(rules.colours(), 3);
        assert_eq!(rules.matrix(), &SAMPLE_MATRIX);
        assert_eq!(rules, load_rules(&path).unwrap());
    }

    #[test]
    fn native_host_reports_a_bad_path_as_load_rules_does() {
        for relative in [
            "rules/nope.toml",
            "crates/rules/tests/fixtures/bad_weight.toml",
            "rules",
        ] {
            let path = workspace(relative);
            let message = NativeHost::default()
                .load_rules(path.to_str().unwrap())
                .unwrap_err();
            assert_eq!(message, load_rules(&path).unwrap_err(), "{relative}");
            assert_eq!(message.lines().count(), 1, "{message}");
        }
    }

    #[test]
    fn native_host_arguments_are_this_process_s_without_the_program_name() {
        // The test binary's own command line: whatever it is, the host gives it as text,
        // one entry shorter than the full list.
        let expected: Vec<String> = std::env::args().skip(1).collect();
        assert_eq!(NativeHost::default().args().unwrap(), expected);
        assert_eq!(expected.len() + 1, std::env::args_os().count());
    }

    #[test]
    fn utf8_args_passes_plain_arguments_through() {
        let none = utf8_args(std::iter::empty()).unwrap();
        assert!(none.is_empty());
        let given = ["7", "--rules", "dir/a b.toml", "", "caf\u{e9}"];
        let args = utf8_args(given.iter().map(OsString::from)).unwrap();
        assert_eq!(args, given);
    }

    #[cfg(unix)]
    #[test]
    fn utf8_args_names_the_position_of_a_non_utf8_argument() {
        use std::os::unix::ffi::OsStringExt;

        let bad = || OsString::from_vec(vec![b'a', 0xff, b'b']);
        let message = utf8_args([bad()].into_iter()).unwrap_err();
        assert_eq!(
            message,
            "argument 1 is not valid UTF-8 (usage: gameofme [SEED] [--rules PATH])"
        );
        let message =
            utf8_args([OsString::from("7"), OsString::from("--rules"), bad(), bad()].into_iter())
                .unwrap_err();
        assert!(message.starts_with("argument 3 is not valid UTF-8 "));
        assert_eq!(message.lines().count(), 1);
    }

    #[test]
    fn memory_host_gives_back_its_arguments() {
        let host = MemoryHost {
            args: vec!["4".into(), "--rules".into(), "herds".into()],
            ..MemoryHost::default()
        };
        assert_eq!(host.args().unwrap(), ["4", "--rules", "herds"]);
        assert!(MemoryHost::default().args().unwrap().is_empty());
    }

    #[test]
    fn memory_host_resolves_rules_by_library_name() {
        let host = MemoryHost {
            args: Vec::new(),
            library: vec![library_text("sample"), library_text("herds")],
            ..MemoryHost::default()
        };
        let (rules, name) = host.load_rules("herds").unwrap();
        assert_eq!(name, "herds");
        assert_eq!(rules.colours(), 6);
        assert_eq!(rules, load_rules(&workspace("rules/herds.toml")).unwrap());
        let (rules, name) = host.load_rules("sample").unwrap();
        assert_eq!(name, "sample");
        assert_eq!(rules.matrix(), &SAMPLE_MATRIX);
    }

    #[test]
    fn memory_host_rejects_an_unknown_name_and_names_it() {
        let host = MemoryHost {
            args: Vec::new(),
            library: vec![library_text("sample")],
            ..MemoryHost::default()
        };
        // A path means nothing to a host without files, even one that exists on this disk.
        let path = workspace("rules/sample.toml");
        for value in ["herds", "Sample", "sample.toml", path.to_str().unwrap()] {
            let message = host.load_rules(value).unwrap_err();
            assert_eq!(message, format!("no library entry named {value}"));
        }
    }

    #[test]
    fn memory_host_reports_a_bad_entry_in_one_line_naming_it() {
        let host = MemoryHost {
            args: Vec::new(),
            library: vec![("broken".into(), "format = 1\nname = \n".into())],
            ..MemoryHost::default()
        };
        let message = host.load_rules("broken").unwrap_err();
        assert!(message.starts_with("broken: "), "{message}");
        assert!(message.contains("line 2"), "{message}");
        assert_eq!(message.lines().count(), 1, "{message}");
    }

    // --- the library ---

    fn native_on(library_dir: PathBuf, save_dir: PathBuf) -> NativeHost {
        NativeHost {
            library_dir,
            save_dir,
        }
    }

    /// A directory for one test, removed when the guard is dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("gameofme-host-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_default_native_host_uses_rules_and_saved_rules() {
        let host = NativeHost::default();
        assert_eq!(host.library_dir, Path::new("rules"));
        assert_eq!(host.save_dir, Path::new("saved-rules"));
    }

    #[test]
    fn native_host_library_is_the_twelve_rule_files_in_file_name_order() {
        let host = native_on(workspace("rules"), workspace("target/never-written"));
        let library = host.library().unwrap();
        let names: Vec<&str> = library.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            [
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
                "sample"
            ]
        );
        for entry in &library {
            let file = entry
                .file
                .as_ref()
                .unwrap_or_else(|error| panic!("{}: {error}", entry.name));
            let path = workspace(&format!("rules/{}.toml", entry.name));
            assert_eq!(file, &gameofme_rules::load(&path).unwrap());
        }
        assert_eq!(
            library[11].file.as_ref().unwrap().rules.matrix(),
            &SAMPLE_MATRIX
        );
    }

    #[test]
    fn native_host_without_its_library_directory_says_it_was_not_found() {
        let host = native_on(
            workspace("no-such-rules"),
            workspace("target/never-written"),
        );
        let message = host.library().unwrap_err();
        assert!(message.ends_with("no-such-rules/ not found"), "{message}");
        assert_eq!(message.lines().count(), 1);
        // The default host, run from somewhere without a `rules` directory, reads exactly so.
        let relative = native_on(PathBuf::from("no-such-rules"), PathBuf::from("x"));
        assert_eq!(relative.library().unwrap_err(), "no-such-rules/ not found");

        // A library "directory" that is a file is no library either.
        let message = native_on(workspace("rules/sample.toml"), PathBuf::from("x"))
            .library()
            .unwrap_err();
        assert!(message.starts_with("cannot read "), "{message}");
        assert!(message.contains("sample.toml/: "), "{message}");
        assert_eq!(message.lines().count(), 1);
    }

    #[test]
    fn native_host_library_reports_a_bad_file_as_an_entry_with_one_line() {
        let scratch = Scratch::new("library");
        std::fs::copy(workspace("rules/sample.toml"), scratch.0.join("good.toml")).unwrap();
        std::fs::write(scratch.0.join("bad.toml"), "format = 1\nname = \n").unwrap();
        std::fs::write(scratch.0.join("notes.txt"), "not a rule file").unwrap();
        let host = native_on(scratch.0.clone(), scratch.0.join("saves"));
        let library = host.library().unwrap();
        assert_eq!(library.len(), 2);
        assert_eq!(library[0].name, "bad");
        let error = library[0].file.as_ref().unwrap_err();
        assert!(error.contains("bad.toml: "), "{error}");
        assert!(error.contains("line 2"), "{error}");
        assert_eq!(error.lines().count(), 1, "{error}");
        assert_eq!(library[1].name, "good");
        assert_eq!(
            library[1].file.as_ref().unwrap().rules.matrix(),
            &SAMPLE_MATRIX
        );
        assert!(!scratch.0.join("saves").exists(), "listing creates nothing");
    }

    // --- saving ---

    fn sample_rules() -> RuleSet {
        load_rules(&workspace("rules/sample.toml")).unwrap()
    }

    #[test]
    fn native_host_save_returns_the_path_as_text_and_the_file_loads_back() {
        let scratch = Scratch::new("save");
        let save_dir = scratch.0.join("deep").join("saved-rules");
        let host = native_on(workspace("rules"), save_dir.clone());
        let rules = sample_rules();

        let label = host.save("herds", "A test save.", &rules).unwrap();
        let path = save_dir.join("herds-001.toml");
        assert_eq!(label, path.display().to_string());
        let file = gameofme_rules::load(&path).unwrap();
        assert_eq!(file.rules, rules);
        assert_eq!(file.name, "herds-001");
        assert_eq!(file.description, "A test save.");
        // The label is something `--rules` accepts.
        assert_eq!(
            host.load_rules(&label).unwrap(),
            (rules.clone(), "herds-001".to_owned())
        );

        // A second save never replaces the first.
        let first = std::fs::read(&path).unwrap();
        let label = host.save("herds", "Another.", &rules).unwrap();
        assert_eq!(label, save_dir.join("herds-002.toml").display().to_string());
        assert_eq!(std::fs::read(&path).unwrap(), first);
        assert_eq!(std::fs::read_dir(&save_dir).unwrap().count(), 2);
    }

    #[test]
    fn native_host_save_failures_are_one_line_and_leave_no_file() {
        let scratch = Scratch::new("save-fails");
        let rules = sample_rules();

        // A base the rule file functions refuse: nothing is created, not even the directory.
        let save_dir = scratch.0.join("saved-rules");
        let host = native_on(workspace("rules"), save_dir.clone());
        let message = host.save("Not Allowed", "", &rules).unwrap_err();
        assert!(message.contains("invalid base name"), "{message}");
        assert_eq!(message.lines().count(), 1);
        assert!(!save_dir.exists());

        // A save directory that is a file.
        let blocked = scratch.0.join("blocked");
        std::fs::write(&blocked, "in the way").unwrap();
        let host = native_on(workspace("rules"), blocked.clone());
        let message = host.save("herds", "", &rules).unwrap_err();
        assert!(
            message.starts_with(&format!("{}/: ", blocked.display())),
            "{message}"
        );
        assert_eq!(message.lines().count(), 1);
        assert_eq!(std::fs::read(&blocked).unwrap(), b"in the way");
    }

    #[test]
    fn memory_host_library_gives_each_entry_under_its_name() {
        let host = MemoryHost {
            library: vec![
                library_text("herds"),
                ("broken".into(), "format = 1\nname = \n".into()),
                library_text("sample"),
            ],
            ..MemoryHost::default()
        };
        let library = host.library().unwrap();
        let names: Vec<&str> = library.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["herds", "broken", "sample"]);
        assert_eq!(
            library[0].file.as_ref().unwrap().rules,
            load_rules(&workspace("rules/herds.toml")).unwrap()
        );
        let error = library[1].file.as_ref().unwrap_err();
        assert!(error.starts_with("broken: "), "{error}");
        assert_eq!(error.lines().count(), 1, "{error}");
        assert_eq!(
            library[2].file.as_ref().unwrap().rules.matrix(),
            &SAMPLE_MATRIX
        );
        assert!(MemoryHost::default().library().unwrap().is_empty());
    }

    #[test]
    fn memory_host_numbers_its_saves_and_keeps_their_text() {
        let host = MemoryHost::default();
        let rules = sample_rules();
        let first = host.save("herds", "One.", &rules).unwrap();
        let second = host.save("herds", "Two.", &rules).unwrap();
        let other = host.save("random-7", "Three.", &rules).unwrap();
        assert_eq!(first, "memory:herds-001.toml");
        assert_eq!(second, "memory:herds-002.toml");
        assert!(first.ends_with("-001.toml") && second.ends_with("-002.toml"));
        assert_eq!(other, "memory:random-7-001.toml");

        let saved = host.saved();
        let names: Vec<&str> = saved.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["herds-001.toml", "herds-002.toml", "random-7-001.toml"]
        );
        for ((_, text), (name, description)) in saved.iter().zip([
            ("herds-001", "One."),
            ("herds-002", "Two."),
            ("random-7-001", "Three."),
        ]) {
            let file = gameofme_rules::parse(text).unwrap();
            assert_eq!(file.name, name);
            assert_eq!(file.description, description);
            assert_eq!(file.rules, rules);
        }
        // A clone shares the saves; that is how a test reads what the app saved.
        assert_eq!(host.clone().saved(), saved);
    }

    #[test]
    fn memory_host_refuses_a_bad_base_and_can_be_made_to_fail() {
        let rules = sample_rules();
        let host = MemoryHost::default();
        let message = host.save("Bad Base", "", &rules).unwrap_err();
        assert!(message.contains("invalid base name"), "{message}");
        assert!(host.saved().is_empty());

        let failing = MemoryHost {
            fail_saves: true,
            ..MemoryHost::default()
        };
        assert_eq!(
            failing.save("herds", "", &rules).unwrap_err(),
            "this host cannot save"
        );
        assert!(failing.saved().is_empty());
    }
}
