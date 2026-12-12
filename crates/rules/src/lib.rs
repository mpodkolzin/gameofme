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

use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::{self, Read as _};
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
