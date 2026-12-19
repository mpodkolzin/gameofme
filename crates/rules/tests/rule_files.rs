//! Rule file parsing, writing and loading, through the public API.
//!
//! Every error test asserts that the message alone says where the problem is: a line number
//! for anything the TOML parser reports, a field path (`matrix row R, column C`, a parameter
//! name, `format`) for a rejected value, and the file path for a file that cannot be read.

use std::error::Error as _;
use std::path::{Path, PathBuf};

use gameofme_rules::{MAX_FILE_BYTES, RuleFile, RuleFileError, format_of, load, parse, to_toml};
use gameofme_sim::{Params, Rng, RuleSet, SimError};

const SAMPLE: &str = include_str!("../../../rules/sample.toml");

const PARAM_NAMES: [&str; 6] = [
    "r_repel",
    "r_peak",
    "r_attract",
    "force_strength",
    "friction",
    "max_speed",
];

fn repo_file(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A file in the test scratch directory, removed when the guard is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str, bytes: &[u8]) -> Scratch {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&path, bytes).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The sample with one piece of text replaced. Panics if the text is not there exactly once,
/// so a test cannot pass by editing nothing.
fn sample_with(from: &str, to: &str) -> String {
    assert_eq!(SAMPLE.matches(from).count(), 1, "{from:?} in the sample");
    SAMPLE.replacen(from, to, 1)
}

fn sample_with_rows(rows: &str) -> String {
    sample_with(
        "    [ 0.4,  0.7, -0.5],\n    [-0.5,  0.4,  0.7],\n    [ 0.7, -0.5,  0.4],\n",
        rows,
    )
}

fn message(text: &str) -> String {
    parse(text).unwrap_err().to_string()
}

/// The message of a failure reported by the TOML parser; checks it carries the line.
fn syntax_message(text: &str, line: usize) -> String {
    let error = parse(text).unwrap_err();
    assert!(matches!(error, RuleFileError::Syntax(_)), "{error:?}");
    let message = error.to_string();
    let expected = format!("TOML parse error at line {line}, column ");
    assert!(
        message.starts_with(&expected),
        "wanted line {line}: {message}"
    );
    message
}

fn rule_file(
    name: &str,
    description: &str,
    colours: usize,
    matrix: Vec<f32>,
    params: Params,
) -> RuleFile {
    RuleFile {
        name: name.to_owned(),
        description: description.to_owned(),
        rules: RuleSet::new(colours, matrix, params).unwrap(),
    }
}

/// Equality that also tells `0.0` from `-0.0`, which `==` on floats does not.
fn assert_same(a: &RuleFile, b: &RuleFile) {
    assert_eq!(a, b);
    let bits = |f: &RuleFile| -> Vec<u32> {
        let p = f.rules.params();
        f.rules
            .matrix()
            .iter()
            .chain(&[
                p.r_repel,
                p.r_peak,
                p.r_attract,
                p.force_strength,
                p.friction,
                p.max_speed,
            ])
            .map(|v| v.to_bits())
            .collect()
    };
    assert_eq!(bits(a), bits(b));
}

fn assert_round_trips(file: &RuleFile) {
    let text = to_toml(file);
    let back = parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
    assert_same(&back, file);
}

// --- the sample and the fixtures ---

#[test]
fn sample_file_loads_and_equals_the_value_built_in_code() {
    let file = load(&repo_file("rules/sample.toml")).unwrap();
    let expected = rule_file(
        "sample",
        "Format sample: three colours, each drawn to the next and pushed away by the previous.\n\
         Not a library entry; its behaviour has not been characterised.\n",
        3,
        vec![0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4],
        Params::default(),
    );
    assert_same(&file, &expected);
    assert_same(&parse(SAMPLE).unwrap(), &expected);
}

#[test]
fn rows_are_subjects_and_columns_are_others() {
    let rules = parse(SAMPLE).unwrap().rules;
    // Row 0, column 1 is 0.7 in the file; row 1, column 0 is -0.5.
    assert_eq!(rules.weight(0, 1), 0.7);
    assert_eq!(rules.weight(1, 0), -0.5);
    assert_eq!(rules.weight(2, 0), 0.7);
    assert_eq!(rules.weight(0, 2), -0.5);
}

#[test]
fn writing_the_sample_reproduces_the_file_byte_for_byte() {
    assert_eq!(to_toml(&parse(SAMPLE).unwrap()), SAMPLE);
}

#[test]
fn still_fixture_is_two_colours_with_a_zero_matrix_and_default_params() {
    let file = load(&fixture("still.toml")).unwrap();
    assert_eq!(file.name, "still");
    assert_eq!(file.rules.colours(), 2);
    assert_eq!(file.rules.matrix(), &[0.0; 4]);
    assert_eq!(file.rules.params(), &Params::default());
}

#[test]
fn bad_weight_fixture_reports_row_1_column_2() {
    let error = load(&fixture("bad_weight.toml")).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidWeight {
                subject: 1,
                other: 2,
                value: 1.5
            })
        ),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("matrix row 1, column 2 is 1.5"),
        "{message}"
    );
    assert!(message.contains("count from 0"), "{message}");
}

// --- round trips ---

#[test]
fn round_trip_for_1_3_6_and_256_colours() {
    for (colours, seed) in [(1, 11), (3, 12), (6, 13), (256, 14)] {
        let rules = RuleSet::random(colours, Params::default(), &mut Rng::new(seed)).unwrap();
        let file = RuleFile {
            name: format!("random {colours}"),
            description: String::new(),
            rules,
        };
        let text = to_toml(&file);
        assert!((text.len() as u64) < MAX_FILE_BYTES, "{} bytes", text.len());
        assert_round_trips(&file);
        // One line per matrix row.
        assert_eq!(
            text.lines().filter(|l| l.starts_with("    [")).count(),
            colours
        );
    }
}

#[test]
fn round_trip_for_extreme_legal_values() {
    let below_one = f32::from_bits(1.0_f32.to_bits() - 1);
    let weights = vec![
        1.0,
        -1.0,
        0.0,
        -0.0,
        below_one,
        -below_one,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
        -f32::from_bits(1),
        1e-7,
        0.1,
        1.0 / 3.0,
        -2.0 / 3.0,
        0.999_999,
        1.5e-30,
        0.5,
    ];
    let all = |v: f32| Params {
        r_repel: v,
        r_peak: v,
        r_attract: v,
        force_strength: v,
        friction: v,
        max_speed: v,
    };
    let odd = Params {
        r_repel: f32::MIN_POSITIVE,
        r_peak: 1e-7,
        r_attract: 16_777_217.0,
        force_strength: 3.402_823_5e38,
        friction: 0.1,
        max_speed: 1e16,
    };
    for params in [all(0.0), all(f32::MIN_POSITIVE), all(f32::MAX), odd] {
        assert_round_trips(&rule_file("extreme", "", 4, weights.clone(), params));
    }
}

#[test]
fn round_trip_for_many_random_bit_patterns() {
    // Weights and parameters drawn from raw bits, so exponents of every size appear.
    let mut rng = Rng::new(2026);
    let mut float = |limit: f32| loop {
        let v = f32::from_bits(
            (rng.next_f32() * 4_294_967_040.0) as u32 ^ (rng.next_f32() * 65_536.0) as u32,
        );
        if v.is_finite() && v.abs() <= limit && (v == 0.0 || v.is_normal()) {
            return v;
        }
    };
    for _ in 0..200 {
        let matrix: Vec<f32> = (0..9).map(|_| float(1.0)).collect();
        let mut radii = [
            float(f32::MAX).abs(),
            float(f32::MAX).abs(),
            float(f32::MAX).abs(),
        ];
        radii.sort_by(f32::total_cmp);
        let params = Params {
            r_repel: radii[0],
            r_peak: radii[1],
            r_attract: radii[2],
            force_strength: float(f32::MAX).abs(),
            friction: float(f32::MAX).abs(),
            max_speed: float(f32::MAX).abs(),
        };
        assert_round_trips(&rule_file("bits", "", 3, matrix, params));
    }
}

#[test]
fn round_trip_for_awkward_names_and_descriptions() {
    let strings = [
        "",
        "plain",
        "double \"quotes\" and 'single' ones",
        "three \"\"\" in a row and ''' too",
        "back\\slash \\n is not a newline",
        "line one\nline two\n",
        "\nstarts with a newline",
        "windows\r\nline ending",
        "tab\there, bell \u{7}, nul \u{0}, delete \u{7f}",
        "caf\u{e9} \u{65e5}\u{672c}\u{8a9e} \u{1f9ea} \u{442}\u{435}\u{441}\u{442}",
        "# not a comment\n[params]\nfriction = 9\n",
        "trailing backslash \\",
        "  leading and trailing spaces  ",
    ];
    for name in strings {
        for description in strings {
            let file = rule_file(name, description, 1, vec![0.25], Params::default());
            let back = parse(&to_toml(&file)).unwrap_or_else(|e| panic!("{e}\n{}", to_toml(&file)));
            assert_eq!(back.name, name);
            assert_eq!(back.description, description);
            assert_same(&back, &file);
        }
    }
}

#[test]
fn written_file_declares_the_format_of_its_rules_and_all_six_parameters() {
    let file = parse(SAMPLE).unwrap();
    let text = to_toml(&file);
    // The version written is the lowest that can express the value, not the newest read.
    assert_eq!(format_of(&file.rules), 1);
    assert!(text.contains(&format!("\nformat = {}\n", format_of(&file.rules))));
    for name in PARAM_NAMES {
        assert_eq!(text.matches(&format!("\n{name} = ")).count(), 1, "{name}");
    }
}

// --- accepted variations ---

#[test]
fn integer_literals_are_accepted_as_numbers() {
    let text = "format = 1\nname = \"ints\"\nmatrix = [[1, -1], [0, 1]]\n\
                [params]\nr_repel = 25\nr_peak = 50\nr_attract = 75\n\
                force_strength = 100\nfriction = 2\nmax_speed = 200\n";
    let file = parse(text).unwrap();
    assert_eq!(file.rules.matrix(), &[1.0, -1.0, 0.0, 1.0]);
    assert_eq!(file.rules.params(), &Params::default());
}

#[test]
fn description_is_optional_and_defaults_to_empty() {
    let text = sample_with(
        "description = \"\"\"\nFormat sample: three colours, each drawn to the next and pushed away by the previous.\nNot a library entry; its behaviour has not been characterised.\n\"\"\"\n",
        "",
    );
    let file = parse(&text).unwrap();
    assert_eq!(file.description, "");
    assert_eq!(file.rules, parse(SAMPLE).unwrap().rules);
}

// --- errors reported by the TOML parser: each carries the line ---

#[test]
fn empty_file_reports_the_missing_format_key() {
    let message = syntax_message("", 1);
    assert!(message.contains("missing field `format`"), "{message}");
    let message = syntax_message("# only a comment\n", 1);
    assert!(message.contains("missing field `format`"), "{message}");
}

#[test]
fn missing_format_is_reported_by_name() {
    let message = syntax_message(&sample_with("format = 1\n", ""), 1);
    assert!(message.contains("missing field `format`"), "{message}");
}

#[test]
fn format_3_is_unsupported_even_with_unknown_keys_present() {
    let text = sample_with("format = 1\n", "format = 3\nbrand_new_key = true\n")
        + "\n[dynamics]\nrate = 1.0\n";
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(error, RuleFileError::UnsupportedFormat { found: 3 }),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("unsupported format 3"), "{message}");
    assert!(message.contains("`format`"), "{message}");
    assert!(!message.contains("unknown field"), "{message}");
}

#[test]
fn format_0_is_unsupported() {
    let error = parse(&sample_with("format = 1\n", "format = 0\n")).unwrap_err();
    assert!(
        matches!(error, RuleFileError::UnsupportedFormat { found: 0 }),
        "{error:?}"
    );
}

#[test]
fn format_of_the_wrong_type_reports_its_line() {
    for bad in ["\"1\"", "1.0", "-1", "true"] {
        let message = syntax_message(
            &sample_with("format = 1\n", &format!("format = {bad}\n")),
            2,
        );
        assert!(message.contains("expected u32"), "{message}");
    }
}

#[test]
fn missing_name_is_reported_by_name() {
    let message = syntax_message(&sample_with("name = \"sample\"\n", ""), 1);
    assert!(message.contains("missing field `name`"), "{message}");
}

#[test]
fn missing_matrix_and_missing_params_are_reported_by_name() {
    let message = syntax_message(&sample_with_rows("").replace("matrix = [\n]\n", ""), 1);
    assert!(message.contains("missing field `matrix`"), "{message}");

    let without_params = SAMPLE.split("[params]").next().unwrap();
    let message = syntax_message(without_params, 1);
    assert!(message.contains("missing field `params`"), "{message}");
}

#[test]
fn each_missing_parameter_is_reported_by_name_at_the_params_table() {
    let params_line = 1 + SAMPLE.lines().position(|l| l == "[params]").unwrap();
    for name in PARAM_NAMES {
        let line = SAMPLE
            .lines()
            .find(|l| l.starts_with(&format!("{name} = ")))
            .unwrap();
        let text = sample_with(&format!("{line}\n"), "");
        let message = syntax_message(&text, params_line);
        assert!(
            message.contains(&format!("missing field `{name}`")),
            "{message}"
        );
    }
}

#[test]
fn unknown_top_level_key_is_reported_with_its_line() {
    let message = syntax_message(
        &sample_with("name = \"sample\"\n", "name = \"sample\"\ncolours = 3\n"),
        4,
    );
    assert!(message.contains("unknown field `colours`"), "{message}");
    assert!(
        message.contains("`matrix`"),
        "lists the valid keys: {message}"
    );
}

#[test]
fn unknown_key_in_params_is_reported_with_its_line() {
    let line = 1 + SAMPLE.lines().position(|l| l == "friction = 2.0").unwrap();
    let message = syntax_message(&sample_with("friction = 2.0", "frictoin = 2.0"), line);
    assert!(message.contains("unknown field `frictoin`"), "{message}");
    assert!(
        message.contains("`friction`"),
        "lists the valid keys: {message}"
    );
}

#[test]
fn unknown_table_is_reported_with_its_line() {
    let text = format!("{SAMPLE}\n[run]\nparticles = 1000\n");
    let line = 1 + text.lines().position(|l| l == "[run]").unwrap();
    let message = syntax_message(&text, line);
    assert!(message.contains("unknown field `run`"), "{message}");
}

#[test]
fn duplicate_key_is_reported_with_its_line() {
    let line = 1 + SAMPLE.lines().position(|l| l == "friction = 2.0").unwrap();
    let message = syntax_message(
        &sample_with("friction = 2.0\n", "friction = 2.0\nfriction = 3.0\n"),
        line + 1,
    );
    assert!(message.contains("duplicate key"), "{message}");

    let message = syntax_message(&sample_with("format = 1\n", "format = 1\nformat = 1\n"), 3);
    assert!(message.contains("duplicate key"), "{message}");
}

#[test]
fn string_where_a_number_belongs_is_reported_with_its_line() {
    let line = 1 + SAMPLE.lines().position(|l| l == "friction = 2.0").unwrap();
    let message = syntax_message(&sample_with("friction = 2.0", "friction = \"2.0\""), line);
    assert!(
        message.contains("invalid type: string \"2.0\""),
        "{message}"
    );

    let message = syntax_message(
        &sample_with("[-0.5,  0.4,  0.7]", "[-0.5,  \"x\",  0.7]"),
        14,
    );
    assert!(message.contains("invalid type: string \"x\""), "{message}");
}

#[test]
fn number_where_the_name_belongs_is_reported_with_its_line() {
    let message = syntax_message(&sample_with("name = \"sample\"", "name = 7"), 3);
    assert!(message.contains("expected a string"), "{message}");
}

#[test]
fn broken_toml_is_reported_with_its_line() {
    let message = syntax_message(&sample_with("friction = 2.0", "friction = "), 23);
    assert!(
        message.contains("friction"),
        "shows the source line: {message}"
    );
    syntax_message(&sample_with("friction = 2.0", "friction = 1e999"), 23);
}

// --- shape errors found by the loader ---

#[test]
fn ragged_row_reports_the_row_and_its_length() {
    let text = sample_with("[-0.5,  0.4,  0.7]", "[-0.5,  0.4]");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::MatrixNotSquare {
                row: 1,
                len: 2,
                colours: 3
            }
        ),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("matrix row 1 has 2 entries"), "{message}");
    assert!(message.contains("3 rows"), "{message}");
    assert!(message.contains("count from 0"), "{message}");

    // The last row, too long.
    let text = sample_with("[ 0.7, -0.5,  0.4]", "[ 0.7, -0.5,  0.4, 0.0]");
    assert!(message_contains(&text, "matrix row 2 has 4 entries"));
}

fn message_contains(text: &str, part: &str) -> bool {
    let message = message(text);
    assert!(message.contains(part), "{message:?} lacks {part:?}");
    true
}

#[test]
fn non_square_matrix_reports_the_first_row() {
    // Two rows of three: every row has the same length, but it is not the row count.
    let text = sample_with_rows("    [0.1, 0.2, 0.3],\n    [0.4, 0.5, 0.6],\n");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::MatrixNotSquare {
                row: 0,
                len: 3,
                colours: 2
            }
        ),
        "{error:?}"
    );
    assert!(message_contains(&text, "matrix row 0 has 3 entries"));

    // Three rows of two.
    let text = sample_with_rows("    [0.1, 0.2],\n    [0.3, 0.4],\n    [0.5, 0.6],\n");
    assert!(message_contains(&text, "matrix row 0 has 2 entries"));

    // A flat list is a type error, reported with its line.
    let message = syntax_message(&sample_with_rows("    0.1, 0.2, 0.3, 0.4,\n"), 13);
    assert!(message.contains("expected a sequence"), "{message}");
}

#[test]
fn empty_matrix_reports_zero_rows() {
    let text = sample_with_rows("");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidColourCount { colours: 0 })
        ),
        "{error:?}"
    );
    assert!(message_contains(&text, "matrix has 0 rows"));
    assert!(message_contains(&text, "between 1 and 256"));
}

/// The row count is checked before the rows' lengths: "every row needs 257 entries" would be
/// advice that then fails the colour limit.
#[test]
fn row_count_outside_1_to_256_is_reported_before_the_row_lengths() {
    // 257 rows of one entry each: not square either, but the row count comes first.
    let text = sample_with_rows(&"    [0.0],\n".repeat(257));
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidColourCount { colours: 257 })
        ),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("matrix has 257 rows"), "{message}");
    assert!(message.contains("between 1 and 256"), "{message}");
    assert!(!message.contains("entries"), "{message}");

    // 300 ragged rows, too.
    let text = sample_with_rows(&"    [0.0, 0.0],\n    [],\n".repeat(150));
    assert!(message_contains(&text, "matrix has 300 rows"));

    // No rows.
    let text = sample_with_rows("");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidColourCount { colours: 0 })
        ),
        "{error:?}"
    );
    assert!(message_contains(&text, "matrix has 0 rows"));

    // A row count inside the limit still gets the row message: three ragged rows, 256 rows
    // of one entry, and one empty row.
    let text = sample_with("[-0.5,  0.4,  0.7]", "[-0.5,  0.4]");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::MatrixNotSquare {
                row: 1,
                len: 2,
                colours: 3
            }
        ),
        "{error:?}"
    );
    assert!(message_contains(&text, "matrix row 1 has 2 entries"));
    let text = sample_with_rows(&"    [0.0],\n".repeat(256));
    assert!(message_contains(
        &text,
        "matrix row 0 has 1 entries; the matrix has 256 rows"
    ));
    let text = sample_with_rows("    [],\n");
    assert!(message_contains(&text, "matrix row 0 has 0 entries"));
}

#[test]
fn matrix_of_257_rows_reports_the_row_count() {
    let row = format!("    [{}],\n", vec!["0.0"; 257].join(", "));
    let text = sample_with_rows(&row.repeat(257));
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidColourCount { colours: 257 })
        ),
        "{error:?}"
    );
    assert!(message_contains(&text, "matrix has 257 rows"));
    assert!(message_contains(&text, "between 1 and 256"));

    // One row fewer is the largest matrix there is, and loads.
    let row = format!("    [{}],\n", vec!["0.0"; 256].join(", "));
    assert_eq!(
        parse(&sample_with_rows(&row.repeat(256)))
            .unwrap()
            .rules
            .colours(),
        256
    );
}

// --- value errors from the core: each carries the field path ---

#[test]
fn weight_out_of_range_reports_its_row_and_column() {
    let text = sample_with("[-0.5,  0.4,  0.7]", "[-0.5,  0.4,  1.5]");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidWeight {
                subject: 1,
                other: 2,
                value: 1.5
            })
        ),
        "{error:?}"
    );
    assert!(message_contains(
        &text,
        "matrix row 1, column 2 is 1.5; weights must be in [-1, 1]"
    ));
    assert!(message_contains(&text, "rows and columns count from 0"));

    let text = sample_with("[ 0.7, -0.5,  0.4]", "[-1.25, -0.5,  0.4]");
    assert!(message_contains(&text, "matrix row 2, column 0 is -1.25"));
}

#[test]
fn nan_weight_reports_its_row_and_column() {
    for (literal, shown) in [("nan", "NaN"), ("+nan", "NaN"), ("-nan", "NaN")] {
        let text = sample_with("[ 0.4,  0.7, -0.5]", &format!("[ 0.4,  {literal}, -0.5]"));
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::Invalid(SimError::InvalidWeight { subject: 0, other: 1, value })
                    if value.is_nan()
            ),
            "{error:?}"
        );
        assert!(message_contains(
            &text,
            &format!("matrix row 0, column 1 is {shown}")
        ));
    }
}

#[test]
fn infinite_weight_reports_its_row_and_column() {
    for (literal, shown) in [("inf", "inf"), ("+inf", "inf"), ("-inf", "-inf")] {
        let text = sample_with("[-0.5,  0.4,  0.7]", &format!("[{literal},  0.4,  0.7]"));
        assert!(message_contains(
            &text,
            &format!("matrix row 1, column 0 is {shown};")
        ));
    }
    // Finite in the file, but beyond what an `f32` holds.
    let text = sample_with("[-0.5,  0.4,  0.7]", "[1e300,  0.4,  0.7]");
    assert!(message_contains(&text, "matrix row 1, column 0 is inf;"));
}

#[test]
fn unordered_radii_report_all_three_names_and_values() {
    let text = sample_with("r_peak = 50.0", "r_peak = 90.0");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::UnorderedRadii { .. })
        ),
        "{error:?}"
    );
    for part in [
        "r_repel is 25.0",
        "r_peak is 90.0",
        "r_attract is 75.0",
        "[params]",
    ] {
        assert!(message_contains(&text, part));
    }
}

#[test]
fn each_bad_parameter_reports_its_own_name() {
    for name in PARAM_NAMES {
        let line = SAMPLE
            .lines()
            .find(|l| l.starts_with(&format!("{name} = ")))
            .unwrap();
        for (literal, shown) in [
            ("-2.5", "-2.5"),
            ("nan", "NaN"),
            ("inf", "inf"),
            ("1e-40", "1e-40"),
        ] {
            let text = sample_with(line, &format!("{name} = {literal}"));
            let error = parse(&text).unwrap_err();
            assert!(
                matches!(
                    error,
                    RuleFileError::Invalid(SimError::InvalidParam { field, .. }) if field == name
                ),
                "{name} = {literal}: {error:?}"
            );
            assert!(message_contains(
                &text,
                &format!("parameter {name} is {shown};")
            ));
        }
    }
}

#[test]
fn a_bad_weight_is_reported_before_a_bad_parameter() {
    let text = sample_with("[-0.5,  0.4,  0.7]", "[-0.5,  0.4,  1.5]")
        .replace("friction = 2.0", "friction = -1");
    assert!(message_contains(&text, "matrix row 1, column 2"));
}

// --- load: errors about the file itself carry its path ---

#[test]
fn missing_file_reports_the_path() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no_such_rule_file.toml");
    let error = load(&path).unwrap_err();
    assert!(
        matches!(&error, RuleFileError::Io { path: p, source }
            if p == &path && source.kind() == std::io::ErrorKind::NotFound),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("no_such_rule_file.toml"), "{message}");
    assert!(error.source().is_some());
}

#[test]
fn directory_reports_the_path() {
    let path = fixture("");
    let error = load(&path).unwrap_err();
    assert!(matches!(error, RuleFileError::Io { .. }), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("fixtures"), "{message}");
    assert!(message.starts_with("cannot read "), "{message}");
}

#[test]
fn file_over_the_size_limit_is_rejected_without_being_parsed() {
    // A valid file padded with a comment to one byte over the limit.
    let mut bytes = SAMPLE.as_bytes().to_vec();
    bytes.extend_from_slice(b"# ");
    bytes.resize(MAX_FILE_BYTES as usize + 1, b'x');
    let scratch = Scratch::new("too_large.toml", &bytes);
    let error = load(&scratch.0).unwrap_err();
    assert!(
        matches!(&error, RuleFileError::TooLarge { path, bytes }
            if path == &scratch.0 && *bytes == MAX_FILE_BYTES + 1),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("too_large.toml"), "{message}");
    assert!(
        message.contains(&(MAX_FILE_BYTES + 1).to_string()),
        "{message}"
    );
    assert!(message.contains(&MAX_FILE_BYTES.to_string()), "{message}");
}

#[test]
fn file_exactly_at_the_size_limit_loads() {
    let mut bytes = SAMPLE.as_bytes().to_vec();
    bytes.extend_from_slice(b"# ");
    bytes.resize(MAX_FILE_BYTES as usize, b'x');
    let scratch = Scratch::new("at_limit.toml", &bytes);
    assert_eq!(load(&scratch.0).unwrap(), parse(SAMPLE).unwrap());
}

#[test]
fn invalid_utf8_reports_the_path_and_the_line() {
    // The bad byte is in the name, on line 3.
    let mut bytes = SAMPLE.as_bytes().to_vec();
    let at = SAMPLE.find("sample\"").unwrap();
    bytes[at] = 0xFF;
    let scratch = Scratch::new("invalid_utf8.toml", &bytes);
    let error = load(&scratch.0).unwrap_err();
    assert!(
        matches!(&error, RuleFileError::Io { source, .. }
            if source.kind() == std::io::ErrorKind::InvalidData),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("invalid_utf8.toml"), "{message}");
    assert!(message.contains("not valid UTF-8 at line 3"), "{message}");
    assert!(message.contains(&format!("byte offset {at}")), "{message}");
}

#[test]
fn load_reports_parse_errors_the_same_way_as_parse() {
    let text = sample_with("friction = 2.0", "frictoin = 2.0");
    let scratch = Scratch::new("typo.toml", text.as_bytes());
    assert_eq!(load(&scratch.0).unwrap_err().to_string(), message(&text));
}

// --- the error type ---

#[test]
fn error_is_a_std_error_with_a_source_where_one_exists() {
    let invalid = parse(&sample_with("friction = 2.0", "friction = -1")).unwrap_err();
    let source = invalid.source().expect("the core's error");
    assert!(source.to_string().starts_with("parameter friction is -1.0"));

    let syntax = parse("").unwrap_err();
    assert!(syntax.source().is_none());
    let boxed: Box<dyn std::error::Error> = Box::new(syntax);
    assert!(boxed.to_string().contains("line 1"));
}

#[test]
fn syntax_message_has_no_trailing_newline() {
    let message = message("");
    assert_eq!(message, message.trim_end());
}

#[test]
fn round_trip_for_the_value_whose_shortest_text_narrows_to_its_neighbour() {
    // An exhaustive scan of every positive `f32` found exactly one value whose shortest text,
    // read as an `f64` and narrowed (which is what the parser does), gives a different `f32`.
    let awkward = f32::from_bits(0x15ae_43fd);
    assert_eq!(format!("{awkward:?}"), "7.038531e-26");
    assert_ne!(
        ("7.038531e-26".parse::<f64>().unwrap() as f32).to_bits(),
        awkward.to_bits(),
        "the premise of this test"
    );
    let params = Params {
        r_repel: awkward,
        r_peak: awkward,
        r_attract: awkward,
        force_strength: awkward,
        friction: awkward,
        max_speed: awkward,
    };
    let file = rule_file(
        "awkward",
        "",
        2,
        vec![awkward, -awkward, 0.0, awkward],
        params,
    );
    assert_round_trips(&file);
    // The value is written with more digits, not in its shortest form.
    assert!(
        !to_toml(&file).contains("7.038531e-26,"),
        "{}",
        to_toml(&file)
    );
}

// --- one line for a terminal ---

/// Paths whose text looks like a line of the parser's source snippet (`1 | text`, `  |`).
const SNIPPET_LIKE_PATHS: [&str; 4] = ["|a.toml", "1|a.toml", "12 | a.toml", "dir|x/007|b.toml"];

#[test]
fn one_line_keeps_a_path_that_looks_like_a_snippet_for_a_syntax_error() {
    let text = sample_with("friction = 2.0", "frictoin = 2.0");
    let error = parse(&text).unwrap_err();
    assert!(matches!(error, RuleFileError::Syntax(_)), "{error:?}");
    assert!(error.to_string().lines().count() > 1, "{error}");
    for path in SNIPPET_LIKE_PATHS {
        let line = error.one_line(Path::new(path));
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(
            line.starts_with(&format!("{path}: TOML parse error at line 23, column 1: ")),
            "{path}: {line}"
        );
        assert!(line.contains("unknown field `frictoin`"), "{line}");
        // The snippet is gone: nothing of the source line or its underline is left.
        assert!(!line.contains("frictoin = 2.0"), "{line}");
        assert!(!line.contains('^'), "{line}");
        assert_eq!(
            line.matches('|').count(),
            path.matches('|').count(),
            "{line}"
        );
    }
}

#[test]
fn one_line_keeps_a_path_that_looks_like_a_snippet_for_a_bad_weight() {
    let error = load(&fixture("bad_weight.toml")).unwrap_err();
    for path in SNIPPET_LIKE_PATHS {
        let line = error.one_line(Path::new(path));
        assert_eq!(
            line,
            format!("{path}: {error}"),
            "the message is the path and the error's own text"
        );
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(line.contains("matrix row 1, column 2 is 1.5"), "{line}");
    }
}

#[test]
fn one_line_drops_the_snippet_and_joins_the_header_and_the_reason() {
    let message = "TOML parse error at line 6, column 1\n  |\n6 | frictoin = 2.0\n  | \
                   ^^^^^^^^\nunknown field `frictoin`, expected one of `r_repel`\n";
    assert_eq!(
        RuleFileError::Syntax(message.to_owned()).one_line(Path::new("a.toml")),
        "a.toml: TOML parse error at line 6, column 1: unknown field `frictoin`, expected one \
         of `r_repel`"
    );
    assert_eq!(
        RuleFileError::Syntax("plain".to_owned()).one_line(Path::new("a.toml")),
        "a.toml: plain"
    );
}

#[test]
fn one_line_prefixes_the_path_for_every_error_that_does_not_carry_it() {
    let path = Path::new("some dir/rules.toml");
    let cases = [
        sample_with("format = 1", "format = 3"),
        sample_with("[-0.5,  0.4,  0.7]", "[-0.5,  0.4]"),
        sample_with_rows(""),
        sample_with("friction = 2.0", "friction = -1.0"),
        sample_with("r_peak = 50.0", "r_peak = 10.0"),
    ];
    for text in cases {
        let error = parse(&text).unwrap_err();
        assert_eq!(
            error.one_line(path),
            format!("some dir/rules.toml: {error}")
        );
    }
}

#[test]
fn one_line_does_not_repeat_the_path_for_errors_that_carry_it() {
    // A missing file: the message names the path that was asked for, once.
    let missing = fixture("no_such_file.toml");
    let error = load(&missing).unwrap_err();
    assert!(matches!(error, RuleFileError::Io { .. }), "{error:?}");
    let line = error.one_line(&missing);
    assert_eq!(line, error.to_string());
    assert!(line.starts_with("cannot read "), "{line}");
    assert_eq!(line.matches("no_such_file.toml").count(), 1, "{line}");

    let too_large = RuleFileError::TooLarge {
        path: PathBuf::from("big.toml"),
        bytes: MAX_FILE_BYTES + 1,
    };
    let line = too_large.one_line(Path::new("big.toml"));
    assert_eq!(line, too_large.to_string());
    assert_eq!(line.matches("big.toml").count(), 1, "{line}");
}

#[test]
fn one_line_has_no_line_break_even_when_the_path_has_one() {
    let error = parse(&sample_with("friction = 2.0", "frictoin = 2.0")).unwrap_err();
    let line = error.one_line(Path::new("odd\nname\r.toml"));
    assert!(!line.contains(['\n', '\r']), "{line:?}");
    assert!(
        line.starts_with("odd name .toml: TOML parse error at line 23"),
        "{line:?}"
    );

    let error = load(Path::new("no\nsuch.toml")).unwrap_err();
    let line = error.one_line(Path::new("no\nsuch.toml"));
    assert!(!line.contains('\n'), "{line:?}");
    assert!(line.starts_with("cannot read no such.toml: "), "{line:?}");
}
