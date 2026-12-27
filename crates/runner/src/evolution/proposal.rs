//! The rule files that somebody outside this program proposes for a generation of an external run
//! (design section 6).
//!
//! [`read_dir`] turns a directory into exactly as many [`Proposal`]s as a generation has places.
//! What is wrong with one file never stops the others: the file uses up its place, and the
//! proposal says why. Only what is wrong with the directory as a whole is an error, and then
//! nothing was used up.
//!
//! # Which file gets which place
//!
//! Every entry of the directory takes a place, from place 0, in the order of the bytes of the
//! names (so `10.toml` comes before `2.toml`). Entries whose name starts with a dot are ignored.
//! The places left over are missing files, and are used up too.
//!
//! A directory without one regular file named `*.toml` is refused as a whole: it is more likely the
//! wrong directory, such as the one above, than a generation given away.
//!
//! # The files are not trusted
//!
//! Only a regular file is opened: a link, a directory or a pipe uses up its place. At most
//! [`MAX_PROPOSAL_BYTES`] are read, and a text with control characters, or with invisible ones that
//! can reorder or hide what a terminal shows, is refused and not stored. A TOML string can still
//! spell such a character with an escape, so everything that is taken out of a file to be shown
//! goes through [`one_line`], and so do the names of the files.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;

use gameofme_sim::RuleSet;
use serde::{Deserialize, Serialize};

use super::archive::{Candidate, CandidateId, Operator};
use super::genome::check;
use super::store::StoreError;

/// The largest proposal. A rule file with six colours needs about 1,000 bytes.
pub const MAX_PROPOSAL_BYTES: usize = 16 * 1024;
/// The most characters kept of an expectation. The whole of it is in the text.
pub const MAX_EXPECTATION: usize = 500;
/// The most characters kept of a reason or a file name.
const MAX_LINE: usize = 300;

/// One place of an external generation: what was proposed for it, as it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    /// The place in the generation, from 0.
    pub index: usize,
    /// The name of the file, on one line; `None` when there was none for this place.
    pub file: Option<String>,
    /// The file's text as it was written; `None` when it was not read, or not fit to be stored.
    pub text: Option<String>,
    /// What its author expects of it: the rule file's `description`, on one line and cut to
    /// [`MAX_EXPECTATION`]. Empty when the file has none; `None` when it is not a rule file.
    pub expectation: Option<String>,
    /// Why the place is used up without a rule set to simulate; `None` when there is one.
    pub unusable: Option<String>,
}

impl Proposal {
    /// A place for which there was no file.
    pub fn missing(index: usize) -> Proposal {
        Proposal {
            index,
            file: None,
            text: None,
            expectation: None,
            unusable: Some("no file was proposed for this place".to_owned()),
        }
    }

    /// The proposal that a file of this name and text makes.
    pub fn from_text(index: usize, file: &str, text: String) -> Proposal {
        if let Some(reason) = unfit(&text) {
            return Proposal::unread(index, file, &reason);
        }
        let (expectation, rules) = read(&text);
        Proposal {
            index,
            file: Some(one_line(file, MAX_LINE)),
            text: Some(text),
            expectation,
            unusable: rules.err(),
        }
    }

    /// A file whose text is not kept.
    fn unread(index: usize, file: &str, reason: &str) -> Proposal {
        Proposal {
            index,
            file: Some(one_line(file, MAX_LINE)),
            text: None,
            expectation: None,
            unusable: Some(one_line(reason, MAX_LINE)),
        }
    }

    /// The candidate to simulate; `None` when the place is used up without one.
    pub fn candidate(&self, generation: u32) -> Option<Candidate> {
        if self.unusable.is_some() {
            return None;
        }
        Some(Candidate {
            id: CandidateId {
                generation,
                index: self.index,
            },
            operator: Operator::External,
            parents: Vec::new(),
            rules: read(self.text.as_ref()?).1.ok()?,
        })
    }

    /// Whether this build makes the same proposal of the stored text. Why a file was not read is
    /// taken as recorded.
    pub(super) fn is_as_made(&self) -> bool {
        match (&self.file, &self.text) {
            (Some(file), Some(text)) => {
                *self == Proposal::from_text(self.index, file, text.clone())
            }
            (Some(file), None) => {
                let reason = self.unusable.as_deref();
                reason.is_some_and(|reason| *self == Proposal::unread(self.index, file, reason))
            }
            (None, _) => *self == Proposal::missing(self.index),
        }
    }
}

/// The expectation and the rule set in the text of a proposal, or why it is not a genome.
fn read(text: &str) -> (Option<String>, Result<RuleSet, String>) {
    let file = match gameofme_rules::parse(text) {
        Ok(file) => file,
        Err(error) => {
            // The line always names a file, and the proposal has the name already.
            let line = error.one_line(Path::new("file"));
            let reason = line.strip_prefix("file: ").unwrap_or(&line);
            return (None, Err(one_line(reason, MAX_LINE)));
        }
    };
    let rules = match check(&file.rules) {
        Ok(()) => Ok(file.rules),
        Err(error) => Err(error.to_string()),
    };
    (Some(one_line(&file.description, MAX_EXPECTATION)), rules)
}

/// Why a text is not even stored.
fn unfit(text: &str) -> Option<String> {
    if text.len() > MAX_PROPOSAL_BYTES {
        return Some(format!(
            "it is larger than {MAX_PROPOSAL_BYTES} bytes, the most allowed"
        ));
    }
    text.split('\n').enumerate().find_map(|(at, line)| {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let bad = line.chars().find(|&c| c != '\t' && is_hostile(c))?;
        Some(format!(
            "line {} has the character U+{:04X}, which is not allowed",
            at + 1,
            u32::from(bad)
        ))
    })
}

/// Control characters, and those that are invisible and can hide or reorder text.
fn is_hostile(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

/// `text` as one line of at most `most` characters that is safe to print: each run of white space
/// is one space, and a character that could disturb a terminal is U+FFFD.
pub(super) fn one_line(text: &str, most: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let line: String = words
        .join(" ")
        .chars()
        .map(|c| if is_hostile(c) { '\u{fffd}' } else { c })
        .collect();
    if line.chars().count() <= most {
        return line;
    }
    line.chars().take(most - 3).chain("...".chars()).collect()
}

/// The proposals in a directory, one for each of `population` places; see the
/// [module documentation](self).
///
/// # Errors
///
/// [`StoreError::Propose`] when there are more entries than places, or when none of them is a
/// regular file named `*.toml`, and [`StoreError::Io`] when the directory cannot be listed. No file
/// was opened then.
pub fn read_dir(dir: &Path, population: usize) -> Result<Vec<Proposal>, StoreError> {
    let listing = |error: &io::Error| StoreError::io("read", dir, error);
    let mut names: Vec<OsString> = Vec::new();
    let mut has_rule_file = false;
    for entry in fs::read_dir(dir).map_err(|error| listing(&error))? {
        let entry = entry.map_err(|error| listing(&error))?;
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        if names.len() == population {
            return Err(StoreError::Propose(format!(
                "{} holds more than {population} files, and a generation has {population} places; \
                 nothing was scored",
                dir.display()
            )));
        }
        // The type of the entry itself: a link is not followed.
        has_rule_file |=
            is_named_toml(Path::new(&name)) && entry.file_type().is_ok_and(|kind| kind.is_file());
        names.push(name);
    }
    if !has_rule_file {
        return Err(StoreError::Propose(format!(
            "there is no regular file named *.toml in {}; the rule files must be in that directory \
             itself, not in one below it. Nothing was scored",
            dir.display()
        )));
    }
    names.sort_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    Ok((0..population)
        .map(|index| match names.get(index) {
            None => Proposal::missing(index),
            Some(name) => {
                let shown = name.to_string_lossy();
                match read_file(&dir.join(name)) {
                    Ok(text) => Proposal::from_text(index, &shown, text),
                    Err(reason) => Proposal::unread(index, &shown, &reason),
                }
            }
        })
        .collect())
}

fn is_named_toml(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "toml")
}

/// The text of a proposal, or why it is not read.
fn read_file(path: &Path) -> Result<String, String> {
    let failed = |error: io::Error| format!("it cannot be read: {error}");
    if !is_named_toml(path) {
        return Err("its name does not end in .toml".to_owned());
    }
    // Before it is opened: that alone would wait for ever on a pipe.
    let kind = path.symlink_metadata().map_err(failed)?.file_type();
    if kind.is_symlink() {
        return Err("it is a link; a proposal must be a file of its own".to_owned());
    }
    if !kind.is_file() {
        return Err("it is not a regular file".to_owned());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            // One more than allowed tells that it is too large.
            file.take(MAX_PROPOSAL_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(failed)?;
    if bytes.len() > MAX_PROPOSAL_BYTES {
        // The cut may have split a character, so it is not looked at as text.
        return Err(format!(
            "it is larger than {MAX_PROPOSAL_BYTES} bytes, the most allowed"
        ));
    }
    String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::store::testing::TempDir;
    use super::*;

    const GOOD: &str = r#"
format = 1
name = "x"
description = "It moves."
matrix = [[0.1, 0.2, 0.3], [0.0, -1.0, 1.0], [0.5, 0.25, -0.01]]
[params]
r_repel = 25
r_peak = 50
r_attract = 75
force_strength = 100
friction = 2
max_speed = 200
"#;

    fn reason(text: &str) -> String {
        let made = Proposal::from_text(0, "a.toml", text.to_owned());
        assert!(made.is_as_made(), "{made:?}");
        assert_eq!(made.candidate(2), None);
        made.unusable.expect("it is refused")
    }

    /// Asserts that nothing in it can disturb a terminal, and that its lines are short.
    fn assert_harmless(proposal: &Proposal) {
        for line in [&proposal.file, &proposal.expectation, &proposal.unusable] {
            let line = line.as_deref().unwrap_or("");
            assert!(!line.contains(is_hostile), "{line:?}");
            assert!(line.chars().count() <= MAX_EXPECTATION);
        }
        let text = proposal.text.as_deref().unwrap_or("");
        assert!(unfit(text).is_none());
    }

    #[test]
    fn a_good_file_gives_its_rule_set_and_expectation() {
        let made = Proposal::from_text(3, "a.toml", GOOD.to_owned());
        assert_eq!(made.unusable, None);
        assert_eq!(made.expectation.as_deref(), Some("It moves."));
        assert_eq!(made.text.as_deref(), Some(GOOD));
        let candidate = made.candidate(4).unwrap();
        assert_eq!(candidate.id.to_string(), "candidate 3 of generation 4");
        assert_eq!(candidate.operator, Operator::External);
        assert_eq!(candidate.rules, gameofme_rules::parse(GOOD).unwrap().rules);
    }

    #[test]
    fn everything_outside_the_genome_is_refused_with_its_reason() {
        for (from, to, needle) in [
            ("max_speed = 200", "max_speed = 400", "max_speed is 400"),
            ("r_repel = 25", "r_repel = 20", "r_repel is 20"),
            ("r_attract = 75", "r_attract = 121", "r_attract is 121"),
            ("r_peak = 50", "r_peak = 80", "r_peak"),
            ("friction = 2", "friction = 0.4", "friction is 0.4"),
            (
                "force_strength = 100",
                "force_strength = 201",
                "force_strength is 201",
            ),
            ("0.1,", "0.105,", "multiples of 0.01"),
            ("0.1,", "1.01,", "1.01"),
            ("0.1,", "nan,", "NaN"),
            ("[0.5, 0.25, -0.01]", "[0.5]", "matrix row 2 has 1 entries"),
            (
                "[0.1, 0.2, 0.3], [0.0, -1.0, 1.0], [0.5, 0.25, -0.01]",
                "[1, 0], [0, 1]",
                "2 colours",
            ),
            ("[params]", "[parms]", "parms"),
            ("format = 1", "format = 9", "unsupported format 9"),
            ("max_speed = 200\n", "", "max_speed"),
        ] {
            let text = GOOD.replacen(from, to, 1);
            assert_ne!(text, GOOD, "{from}");
            let reason = reason(&text);
            assert!(reason.contains(needle), "{to}: {reason}");
        }
        let conversion =
            "[conversion]\nradius = 10\nrules = [{by=0, from=1, to=0, probability=0.1}]";
        let energy = "[energy]\ninitial = [1,1,1]\ndrain = [0,0,0]\nstarve_to = [1,2,0]";
        let adaptation = "[adaptation]\nclustered_fraction = [0.4, 0.6]\nevery = 10\n\
                          integral_gain = 0.1\nproportional_gain = 0.1\nbias_limit = 0.5";
        for (format, table) in [(2, conversion), (3, energy), (4, adaptation)] {
            let text = GOOD.replace("format = 1", &format!("format = {format}"));
            let reason = reason(&format!("{text}{table}\n"));
            assert!(reason.contains("evolution allows none"), "{reason}");
        }
        assert!(reason("").contains("format"));
    }

    #[test]
    fn hostile_text_is_refused_or_made_harmless() {
        for (hostile, name) in [
            ('\u{1b}', "U+001B"),
            ('\u{0}', "U+0000"),
            ('\u{9b}', "U+009B"),
            ('\u{202e}', "U+202E"),
            ('\u{feff}', "U+FEFF"),
        ] {
            let text = GOOD.replace("It moves", &format!("It {hostile}moves"));
            let made = Proposal::from_text(0, "a.toml", text);
            assert_eq!(made.text, None);
            let expected = format!("line 4 has the character {name}, which is not allowed");
            assert_eq!(made.unusable, Some(expected));
            assert_harmless(&made);
        }
        // Windows line ends are no harm, and a tab is none.
        let windows = GOOD.replace('\n', "\r\n").replace("= 25", "=\t25");
        assert_eq!(Proposal::from_text(0, "a.toml", windows).unusable, None);

        // Escapes put them into the parsed text, and into the parser's message.
        let escaped = GOOD.replace("It moves.", "It \\u001b[31m\\n\\tmoves\\u202e.");
        let made = Proposal::from_text(0, "a.toml", escaped);
        let expected = "It \u{fffd}[31m moves\u{fffd}.";
        assert_eq!(made.expectation.as_deref(), Some(expected));
        assert_harmless(&made);
        let made = Proposal::from_text(0, "a.toml", format!("\"\\u001b[31m\" = 1\n{GOOD}"));
        assert!(made.unusable.as_ref().unwrap().contains("[31m"));
        assert_harmless(&made);

        let long = GOOD.replace("It moves.", &"\u{e9} long ".repeat(500));
        let made = Proposal::from_text(0, "a.toml", long);
        let kept = made.expectation.as_ref().unwrap();
        assert!(kept.chars().count() == MAX_EXPECTATION && kept.ends_with("..."));
        assert!(made.is_as_made() && made.unusable.is_none());

        // Deep nesting ends in an error, not in the end of the stack.
        for open in ["[", "{a="] {
            let count = (MAX_PROPOSAL_BYTES - 10) / open.len();
            reason(&format!("format = {}", open.repeat(count)));
        }
        let too_long = format!("{GOOD}{}", "#".repeat(MAX_PROPOSAL_BYTES));
        assert!(Proposal::from_text(0, "a.toml", too_long).text.is_none());
    }

    #[test]
    fn files_take_places_in_the_order_of_their_names_and_the_rest_is_missing() {
        let temp = TempDir::new();
        for name in ["b.toml", "10.toml", "2.toml", "C.toml", ".c.toml"] {
            fs::write(temp.0.join(name), GOOD).unwrap();
        }
        let made = read_dir(&temp.0, 6).unwrap();
        let names: Vec<Option<&str>> = made.iter().map(|one| one.file.as_deref()).collect();
        let expected = ["10.toml", "2.toml", "C.toml", "b.toml"].map(Some);
        assert_eq!(names[..4], expected);
        assert_eq!(made[4..], [Proposal::missing(4), Proposal::missing(5)]);
        assert!(made.iter().enumerate().all(|(at, one)| one.index == at));

        // As many as there are places are allowed, and one more is not.
        assert_eq!(read_dir(&temp.0, 4).unwrap().len(), 4);
        let error = read_dir(&temp.0, 3).unwrap_err().to_string();
        assert!(error.contains("more than 3 files"), "{error}");
    }

    #[test]
    fn a_directory_without_a_rule_file_is_refused_and_one_bad_rule_file_is_enough() {
        let temp = TempDir::new();
        let refused = || {
            let error = read_dir(&temp.0, 4).unwrap_err();
            assert!(matches!(error, StoreError::Propose(_)), "{error:?}");
            let error = error.to_string();
            assert!(error.contains("no regular file named *.toml"), "{error}");
        };
        refused();
        fs::write(temp.0.join(".hidden.toml"), GOOD).unwrap();
        fs::create_dir(temp.0.join("02")).unwrap();
        fs::write(temp.0.join("02/00.toml"), GOOD).unwrap();
        fs::create_dir(temp.0.join("03.toml")).unwrap();
        fs::write(temp.0.join("notes.txt"), GOOD).unwrap();
        refused();

        fs::write(temp.0.join("z.toml"), "nothing").unwrap();
        let made = read_dir(&temp.0, 4).unwrap();
        assert!(made.iter().all(|one| one.unusable.is_some()));
        let names: Vec<Option<&str>> = made.iter().map(|one| one.file.as_deref()).collect();
        assert_eq!(names, ["02", "03.toml", "notes.txt", "z.toml"].map(Some));
    }

    #[cfg(unix)]
    #[test]
    fn links_alone_are_no_rule_files() {
        let temp = TempDir::new();
        let outside = temp.0.join("outside.toml");
        fs::write(&outside, GOOD).unwrap();
        let dir = temp.0.join("proposals");
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("1.toml")).unwrap();
        let error = read_dir(&dir, 4).unwrap_err().to_string();
        assert!(error.contains("no regular file named *.toml"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn what_is_no_plain_file_uses_up_its_place_unopened() {
        use std::os::unix::fs::symlink;
        use std::process::Command;

        let temp = TempDir::new();
        let outside = temp.0.join("outside.toml");
        fs::write(&outside, GOOD).unwrap();
        let dir = temp.0.join("proposals");
        fs::create_dir(&dir).unwrap();
        symlink(&outside, dir.join("1.toml")).unwrap();
        symlink("/dev/zero", dir.join("2.toml")).unwrap();
        fs::create_dir(dir.join("3.toml")).unwrap();
        // Opening it would wait for a writer.
        let pipe = Command::new("mkfifo").arg(dir.join("4.toml")).status();
        assert!(pipe.unwrap().success());
        File::create(dir.join("5.toml"))
            .unwrap()
            .set_len(1 << 40)
            .unwrap();
        fs::write(dir.join("6.toml"), b"name = \"\xff\"").unwrap();
        fs::write(dir.join("7.txt"), GOOD).unwrap();
        fs::write(dir.join("8\u{1b}[2J\n.toml"), GOOD).unwrap();
        let made = read_dir(&dir, 8).unwrap();
        for (one, needle) in made.iter().zip([
            "it is a link",
            "it is a link",
            "not a regular file",
            "not a regular file",
            "larger than 16384 bytes",
            "not UTF-8",
            "does not end in .toml",
        ]) {
            let reason = one.unusable.as_ref().unwrap();
            assert!(reason.contains(needle), "{reason}");
            assert_eq!(one.text, None);
            assert!(one.is_as_made());
            assert_harmless(one);
        }
        let odd = &made[7];
        assert_eq!(odd.file.as_deref(), Some("8\u{fffd}[2J .toml"));
        assert!(odd.unusable.is_none() && odd.is_as_made());
    }

    #[test]
    fn the_example_in_the_skill_is_a_usable_proposal() {
        let skill = "../../.claude/skills/evolution-agent-arm/SKILL.md";
        let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join(skill);
        let text = fs::read_to_string(skill).unwrap();
        let example = text.split("```toml\n").nth(1).unwrap();
        let example = example.split("```").next().unwrap();
        let made = Proposal::from_text(0, "00.toml", example.to_owned());
        assert_eq!(made.unusable, None);
        assert!(made.expectation.unwrap().starts_with("One sentence"));
    }
}
