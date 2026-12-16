//! Rule files: reading and writing a [`RuleSet`] as TOML.
//!
//! A rule file holds a format version, a name, an optional description, the interaction
//! matrix and all six parameters. The format reference is `rules/README.md` at the repository
//! root.
//!
//! This crate checks only the file's shape: that it is TOML with exactly the expected keys,
//! that the format version is one it reads, and that the matrix is square (after the core's
//! limit on the number of rows, so the advice in the "not square" message can be followed). Every rule about
//! the values themselves (weights in `[-1, 1]`, ordered radii and so on) is checked by
//! [`RuleSet::new`] in the core, so the two cannot drift apart.
//!
//! # Example
//!
//! ```
//! let text = r#"
//! format = 1
//! name = "chase"
//! matrix = [
//!     [0.0, 1.0],
//!     [-1.0, 0.0],
//! ]
//!
//! [params]
//! r_repel = 25
//! r_peak = 50
//! r_attract = 75
//! force_strength = 100
//! friction = 2
//! max_speed = 200
//! "#;
//! let file = gameofme_rules::parse(text)?;
//! assert_eq!(file.name, "chase");
//! // Row = subject, column = other: colour 0 is pulled toward colour 1.
//! assert_eq!(file.rules.weight(0, 1), 1.0);
//! assert_eq!(gameofme_rules::parse(&gameofme_rules::to_toml(&file))?, file);
//! # Ok::<(), gameofme_rules::RuleFileError>(())
//! ```

use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use gameofme_sim::{Params, RuleSet, SimError};
use serde::Deserialize;

/// The value of the `format` key this crate reads and writes.
pub const FORMAT_VERSION: u32 = 1;

/// The largest file [`load`] reads. A 256-colour matrix written by [`to_toml`] is well under
/// a megabyte.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// A rule set with the name and description its file gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleFile {
    /// The `name` key.
    pub name: String,
    /// The `description` key; empty when the file has none.
    pub description: String,
    /// The matrix and parameters, already validated by the core.
    pub rules: RuleSet,
}

/// Why a rule file could not be read.
#[derive(Debug)]
pub enum RuleFileError {
    /// The file could not be opened or read, or is not UTF-8.
    Io {
        /// The file that was asked for.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The file is larger than [`MAX_FILE_BYTES`].
    TooLarge {
        /// The file that was asked for.
        path: PathBuf,
        /// The file's size, or the number of bytes read before giving up.
        bytes: u64,
    },
    /// The text is not TOML, or does not have the expected keys and types. Holds the `toml`
    /// crate's message, which gives the line, the column and the offending source line.
    Syntax(String),
    /// The `format` key is not [`FORMAT_VERSION`].
    UnsupportedFormat {
        /// The version the file declares.
        found: u32,
    },
    /// A matrix row does not have one entry per row of the matrix.
    MatrixNotSquare {
        /// The first row with the wrong length, counted from zero.
        row: usize,
        /// The number of entries in that row.
        len: usize,
        /// The number of rows, which is the number of colours.
        colours: usize,
    },
    /// The file has the right shape but the core rejected a value.
    Invalid(SimError),
}

impl fmt::Display for RuleFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuleFileError::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            RuleFileError::TooLarge { path, bytes } => write!(
                f,
                "{} is too large: {bytes} bytes; a rule file may be at most {MAX_FILE_BYTES} \
                 bytes",
                path.display()
            ),
            RuleFileError::Syntax(message) => f.write_str(message),
            RuleFileError::UnsupportedFormat { found } => write!(
                f,
                "unsupported format {found}: the `format` key must be {FORMAT_VERSION}, the \
                 only version this build reads"
            ),
            RuleFileError::MatrixNotSquare { row, len, colours } => write!(
                f,
                "matrix row {row} has {len} entries; the matrix has {colours} rows, so every \
                 row needs {colours} entries (rows count from 0)"
            ),
            // The core's message names the value; the loader adds how the value maps onto the
            // file where the core cannot know it.
            RuleFileError::Invalid(error) => match error {
                SimError::InvalidColourCount { colours } => {
                    write!(f, "matrix has {colours} rows, one per colour: {error}")
                }
                SimError::InvalidWeight { .. } => write!(
                    f,
                    "{error} (rows and columns count from 0; row = subject, column = other)"
                ),
                SimError::InvalidParam { .. } | SimError::UnorderedRadii { .. } => {
                    write!(f, "[params]: {error}")
                }
                other => write!(f, "{other}"),
            },
        }
    }
}

impl RuleFileError {
    /// The error as one line for a terminal, always naming the file.
    ///
    /// `path` is the file that was being read. It is put in front of the message as
    /// `{path}: ` for every variant except [`Io`](RuleFileError::Io) and
    /// [`TooLarge`](RuleFileError::TooLarge), whose messages already name their own path.
    ///
    /// A [`Syntax`](RuleFileError::Syntax) message from the parser spans several lines: a
    /// header with the line and column, a source snippet and the reason. The snippet is
    /// dropped and the rest joined with `: `, so the line, the column and the reason are
    /// kept. Only the parser's text is filtered, never the path, so a path that happens to
    /// look like a snippet line (`1|a.toml`) is still printed.
    ///
    /// Any line break left over, from the path itself or from an operating-system error, is
    /// replaced by a space, so the result never contains one.
    pub fn one_line(&self, path: &Path) -> String {
        let message = match self {
            RuleFileError::Io { .. } | RuleFileError::TooLarge { .. } => self.to_string(),
            RuleFileError::Syntax(message) => {
                format!("{}: {}", path.display(), without_snippet(message))
            }
            other => format!("{}: {other}", path.display()),
        };
        message.replace(['\n', '\r'], " ")
    }
}

/// A `toml` error message without its source snippet.
///
/// The message is a header with the line and column, a snippet of the form
/// `  |` / `6 | text` / `  | ^^^`, and the explanation. The snippet's lines are dropped and
/// the rest joined with `: `.
fn without_snippet(message: &str) -> String {
    let is_snippet = |line: &str| {
        line.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit())
            .starts_with('|')
    };
    message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_snippet(line))
        .collect::<Vec<_>>()
        .join(": ")
}

impl std::error::Error for RuleFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RuleFileError::Io { source, .. } => Some(source),
            RuleFileError::Invalid(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SimError> for RuleFileError {
    fn from(error: SimError) -> RuleFileError {
        RuleFileError::Invalid(error)
    }
}

/// Read first, with unknown keys allowed, so that a file in a later format reports its
/// version instead of whichever new key the strict pass meets first.
#[derive(Deserialize)]
struct Probe {
    format: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    /// Checked through [`Probe`]; listed here so the strict pass accepts the key.
    #[serde(rename = "format")]
    _format: u32,
    name: String,
    #[serde(default)]
    description: String,
    matrix: Vec<Vec<f32>>,
    params: RawParams,
}

/// All six are required: a rule file has no hidden defaults.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawParams {
    r_repel: f32,
    r_peak: f32,
    r_attract: f32,
    force_strength: f32,
    friction: f32,
    max_speed: f32,
}

fn syntax(error: toml::de::Error) -> RuleFileError {
    RuleFileError::Syntax(error.to_string().trim_end().to_owned())
}

/// Parses the text of a rule file.
///
/// The checks run in this order and the first failure is returned: TOML syntax and the
/// `format` key, the format version, the remaining keys and their types, the number of
/// matrix rows (1 to 256, one per colour), the matrix being square, then the values in the
/// order of [`RuleSet::new`].
///
/// A number written as an integer is accepted wherever a number is expected. Numbers are read
/// as `f64` and narrowed to `f32`.
pub fn parse(text: &str) -> Result<RuleFile, RuleFileError> {
    let probe: Probe = toml::from_str(text).map_err(syntax)?;
    if probe.format != FORMAT_VERSION {
        return Err(RuleFileError::UnsupportedFormat {
            found: probe.format,
        });
    }
    let raw: Raw = toml::from_str(text).map_err(syntax)?;

    let colours = raw.matrix.len();
    // The row count is checked before the rows' lengths: "every row needs 257 entries" would
    // be advice that leads straight into the colour limit.
    if !(1..=RuleSet::MAX_COLOURS).contains(&colours) {
        return Err(RuleFileError::Invalid(SimError::InvalidColourCount {
            colours,
        }));
    }
    if let Some((row, entries)) = raw
        .matrix
        .iter()
        .enumerate()
        .find(|(_, entries)| entries.len() != colours)
    {
        return Err(RuleFileError::MatrixNotSquare {
            row,
            len: entries.len(),
            colours,
        });
    }
    let matrix: Vec<f32> = raw.matrix.into_iter().flatten().collect();
    let params = Params {
        r_repel: raw.params.r_repel,
        r_peak: raw.params.r_peak,
        r_attract: raw.params.r_attract,
        force_strength: raw.params.force_strength,
        friction: raw.params.friction,
        max_speed: raw.params.max_speed,
    };
    let rules = RuleSet::new(colours, matrix, params)?;
    Ok(RuleFile {
        name: raw.name,
        description: raw.description,
        rules,
    })
}

/// Reads and parses a rule file.
///
/// At most [`MAX_FILE_BYTES`] + 1 bytes are read, whatever the file's reported size. Text
/// that is not UTF-8 is reported as [`RuleFileError::Io`] with the line of the first bad
/// byte.
pub fn load(path: &Path) -> Result<RuleFile, RuleFileError> {
    let io_error = |source: io::Error| RuleFileError::Io {
        path: path.to_owned(),
        source,
    };
    let too_large = |bytes: u64| RuleFileError::TooLarge {
        path: path.to_owned(),
        bytes,
    };

    let file = File::open(path).map_err(io_error)?;
    let reported = file.metadata().map_err(io_error)?.len();
    if reported > MAX_FILE_BYTES {
        return Err(too_large(reported));
    }
    // The reported size can be wrong (a pipe, a file that is still growing), so the read
    // itself is capped as well.
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(too_large(bytes.len() as u64));
    }

    let text = String::from_utf8(bytes).map_err(|error| {
        let offset = error.utf8_error().valid_up_to();
        let line = 1 + error.as_bytes()[..offset]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        io_error(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the file is not valid UTF-8 at line {line} (byte offset {offset})"),
        ))
    })?;
    parse(&text)
}

/// Writes a number so that [`parse`] reads back exactly the same `f32`.
///
/// `{:?}` gives the shortest text that reads back as the same `f32` when parsed as an `f32`.
/// The parser reads an `f64` and narrows it, and for a very few values those two roundings
/// land on a neighbouring `f32`. Such a value is written in full `f64` precision instead,
/// which narrows back exactly.
fn number(value: f32) -> String {
    let short = format!("{value:?}");
    match short.parse::<f64>() {
        Ok(wide) if (wide as f32).to_bits() == value.to_bits() => short,
        _ => format!("{:?}", f64::from(value)),
    }
}

/// Writes a string as a quoted, escaped TOML string.
fn string(text: &str) -> String {
    toml::Value::String(text.to_owned()).to_string()
}

/// Writes a rule file in the layout of `rules/sample.toml`: one matrix row per line, with the
/// entries right-aligned, and all six parameters.
///
/// `parse(&to_toml(&file))` gives back `file`, bit for bit.
pub fn to_toml(file: &RuleFile) -> String {
    let rules = &file.rules;
    let colours = rules.colours();
    let entries: Vec<String> = rules.matrix().iter().map(|w| number(*w)).collect();
    let width = entries.iter().map(String::len).max().unwrap_or(0);

    let mut out = String::new();
    out.push_str("# gameofme rule file. Format reference: rules/README.md\n");
    // Writing to a `String` cannot fail.
    let _ = writeln!(out, "format = {FORMAT_VERSION}");
    let _ = writeln!(out, "name = {}", string(&file.name));
    let _ = writeln!(out, "description = {}", string(&file.description));
    out.push_str(
        "\n\
         # matrix[subject][other]: the force on a particle of colour `subject` (the row)\n\
         # from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].\n\
         # The number of rows is the number of colours; every row has that many entries.\n\
         matrix = [\n",
    );
    for row in entries.chunks(colours) {
        out.push_str("    [");
        for (column, entry) in row.iter().enumerate() {
            if column > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{entry:>width$}");
        }
        out.push_str("],\n");
    }
    out.push_str("]\n\n[params]\n");
    let params = rules.params();
    for (key, value) in [
        ("r_repel", params.r_repel),
        ("r_peak", params.r_peak),
        ("r_attract", params.r_attract),
        ("force_strength", params.force_strength),
        ("friction", params.friction),
        ("max_speed", params.max_speed),
    ] {
        let _ = writeln!(out, "{key} = {}", number(value));
    }
    out
}

/// Every `*.toml` regular file in `dir` whose name does not start with a dot, sorted by file
/// name, each with the result of [`load`]. `Err` only when the directory cannot be listed.
///
/// The extension is matched exactly, so `x.TOML` is not a rule file. A directory named
/// `x.toml` is left out; a symbolic link is followed, and an entry whose kind cannot be found
/// out (a dangling link, say) is kept so that its [`load`] error reports it. Nothing below
/// `dir` is searched. Each path is `dir` joined with the file name.
///
/// A file that does not load is an `Err` entry in the list and not a failure of the call: the
/// caller decides whether to skip it or to stop.
pub fn load_dir(dir: &Path) -> io::Result<Vec<(PathBuf, Result<RuleFile, RuleFileError>)>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let hidden = name.as_encoded_bytes().first() == Some(&b'.');
        if hidden || Path::new(&name).extension() != Some(OsStr::new("toml")) {
            continue;
        }
        // `metadata` follows links. Only a positive "not a regular file" leaves an entry out.
        if fs::metadata(dir.join(&name)).is_ok_and(|metadata| !metadata.is_file()) {
            continue;
        }
        names.push(name);
    }
    names.sort();
    Ok(names
        .into_iter()
        .map(|name| {
            let path = dir.join(name);
            let loaded = load(&path);
            (path, loaded)
        })
        .collect())
}

/// The highest number [`save_numbered`] uses in a file name.
const LAST_SAVE_NUMBER: u32 = 999;

/// Refuses a base that is not one or more of `a-z`, `0-9` and `-`.
fn check_base(base: &str) -> io::Result<()> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if base.is_empty() || !base.chars().all(allowed) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "invalid base name {base:?}: it must be one or more of the characters a-z, \
                 0-9 and -"
            ),
        ));
    }
    Ok(())
}

/// The file name `<base>-NNN.toml`, without checking `base` or `number`. The one place the
/// name is built: [`render_numbered`] returns this string and [`save_numbered`] looks for it.
fn numbered_file_name(base: &str, number: u32) -> String {
    format!("{base}-{number:03}.toml")
}

/// The file name `<base>-NNN.toml` and the TOML text of a rule file named `<base>-NNN`.
///
/// Pure: touches no file. `base` must be one or more of `a-z`, `0-9` and `-`, and `number`
/// must be from 1 to 999; anything else is [`io::ErrorKind::InvalidInput`]. `NNN` is `number`
/// with leading zeros.
///
/// The text is [`to_toml`]'s. It is parsed back before it is returned, and text that does not
/// give the same name, description and rule set is an [`io::ErrorKind::InvalidData`] error, so
/// whatever is returned can be saved without loss.
pub fn render_numbered(
    base: &str,
    number: u32,
    description: &str,
    rules: &RuleSet,
) -> io::Result<(String, String)> {
    check_base(base)?;
    if !(1..=LAST_SAVE_NUMBER).contains(&number) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid save number {number}: it must be from 1 to {LAST_SAVE_NUMBER}"),
        ));
    }

    let name = format!("{base}-{number:03}");
    let file = RuleFile {
        name: name.clone(),
        description: description.to_owned(),
        rules: rules.clone(),
    };
    let text = to_toml(&file);
    let lossy = |detail: String| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the text written for {name} does not read back as the same rule file: {detail}"
            ),
        )
    };
    match parse(&text) {
        Ok(read_back) if same_file(&read_back, &file) => {
            Ok((numbered_file_name(base, number), text))
        }
        Ok(_) => Err(lossy("a value changed".to_owned())),
        Err(error) => Err(lossy(error.to_string())),
    }
}

/// Whether two rule files are the same bit for bit: `==` on a weight would call `0.0` and
/// `-0.0` equal.
fn same_file(a: &RuleFile, b: &RuleFile) -> bool {
    let bits = |rules: &RuleSet| -> Vec<u32> {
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
    };
    a.name == b.name
        && a.description == b.description
        && a.rules.colours() == b.rules.colours()
        && bits(&a.rules) == bits(&b.rules)
}

/// Writes `rules` to the first free `dir/<base>-NNN.toml`, NNN from 001 to 999, and returns
/// the path. The file's `name` is its stem. Never overwrites.
///
/// `base` is checked as in [`render_numbered`], and the text is rendered and read back,
/// before anything is created. `dir` is created if it is missing, with its parents. A name
/// that something already holds (a file, a directory, a link, even one that points nowhere)
/// is passed over without rendering anything, so the cost does not grow with the numbers
/// taken: the text is rendered only for a number that looks free, which is once unless
/// another program takes that name in the meantime. The file is opened so that the open
/// fails when the name is taken, which makes two programs saving at once safe from each
/// other; that too moves on to the next number. The bytes written are exactly
/// [`render_numbered`]'s text for the number used.
///
/// If the write fails, the file this call created is removed and the error returned. When
/// all 999 names are taken the error is [`io::ErrorKind::AlreadyExists`] and nothing is
/// written.
pub fn save_numbered(
    dir: &Path,
    base: &str,
    description: &str,
    rules: &RuleSet,
) -> io::Result<PathBuf> {
    // Before any path is built from it.
    check_base(base)?;
    let mut dir_made = false;
    for number in 1..=LAST_SAVE_NUMBER {
        // `symlink_metadata` does not follow links, so it also sees a link to nowhere. Any
        // error (a missing directory, or anything worse) leaves the name to the steps
        // below, which report what is wrong.
        let path = dir.join(numbered_file_name(base, number));
        if fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        // Rendered before the directory is made, so text that cannot be saved creates
        // nothing.
        let (file_name, text) = render_numbered(base, number, description, rules)?;
        debug_assert_eq!(path.file_name(), Some(file_name.as_ref()));
        if !dir_made {
            fs::create_dir_all(dir)?;
            dir_made = true;
        }
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        if let Err(error) = file.write_all(text.as_bytes()).and_then(|()| file.flush()) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "every name from {base}-001.toml to {base}-{LAST_SAVE_NUMBER}.toml is taken in {}",
            dir.display()
        ),
    ))
}
