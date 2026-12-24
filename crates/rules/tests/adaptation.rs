//! Format 4: the `[adaptation]` table, through the public API.
//!
//! What is checked: which version is written, that the table is refused under an older
//! `format`, the shape of the table, that every value error of the core reaches the user in
//! terms of the file, that a rule set with an adaptation survives `to_toml`,
//! `render_numbered`, `save_numbered` and `load_dir` bit for bit, and that the text written
//! for a rule set without one is what it was before format 4 existed.

use std::fs;
use std::path::{Path, PathBuf};

use gameofme_rules::{
    RuleFile, RuleFileError, format_of, load, load_dir, parse, render_numbered, save_numbered,
    to_toml,
};
use gameofme_sim::{Adaptation, Conversion, ConversionSet, EnergySet, Params, RuleSet, SimError};

/// A file with every table, as `to_toml` writes it.
const FULL: &str = r#"# gameofme rule file. Format reference: rules/README.md
format = 4
name = "full"
description = ""

# matrix[subject][other]: the force on a particle of colour `subject` (the row)
# from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].
# The number of rows is the number of colours; every row has that many entries.
matrix = [
    [  0.5, -0.25],
    [ 0.75,   0.0],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; `gain` is the energy the converter receives.
[conversion]
radius = 60.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.008, gain = 1.5 },
]

# One entry per colour. A particle loses `drain` energy per second; at zero it becomes
# `starve_to` with that colour's `initial` energy. A colour with drain 0 never starves.
[energy]
initial = [3.0, 0.0]
drain = [1.0, 0.0]
starve_to = [1, 1]

# Holds the share of clustered particles between the two ends of `clustered_fraction` by
# adding one bias to every weight while running. `every` is in steps; `integral_gain` is
# bias per second and per unit of error, `proportional_gain` bias per unit of error.
[adaptation]
clustered_fraction = [0.4, 0.6]
every = 20
integral_gain = 0.06
proportional_gain = 0.1
bias_limit = 2.0
"#;

/// The first line of the comment above each optional table, where the table's text starts.
const CONVERSION_START: &str = "\n# A particle of colour";
const ENERGY_START: &str = "\n# One entry per colour.";
const ADAPTATION_START: &str = "\n# Holds the share";

/// The five lines of the table, as in [`FULL`].
const LINES: [&str; 5] = [
    "clustered_fraction = [0.4, 0.6]\n",
    "every = 20\n",
    "integral_gain = 0.06\n",
    "proportional_gain = 0.1\n",
    "bias_limit = 2.0\n",
];

/// `text` with one piece replaced. Panics if the piece is not there exactly once, so a test
/// cannot pass by editing nothing.
fn with(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from:?} in {text}");
    text.replacen(from, to, 1)
}

/// `FULL` up to the start of one of its tables.
fn before(start: &str) -> &'static str {
    assert_eq!(FULL.matches(start).count(), 1, "{start:?}");
    FULL.split(start).next().unwrap()
}

/// The `[adaptation]` table of `FULL` with its comment.
fn table() -> &'static str {
    &FULL[FULL.find(ADAPTATION_START).unwrap()..]
}

fn hold() -> Adaptation {
    Adaptation {
        low: 0.4,
        high: 0.6,
        every: 20,
        integral_gain: 0.06,
        proportional_gain: 0.1,
        bias_limit: 2.0,
    }
}

/// The matrix of `FULL` with these optional parts.
fn built(conversions: bool, energy: bool, adaptation: Option<Adaptation>) -> RuleSet {
    let mut rules = RuleSet::new(2, vec![0.5, -0.25, 0.75, 0.0], Params::default()).unwrap();
    if energy {
        let set = EnergySet::new(vec![3.0, 0.0], vec![1.0, 0.0], vec![1, 1]).unwrap();
        rules = rules.with_energy(Some(set)).unwrap();
    }
    if conversions {
        let rule = Conversion {
            by: 0,
            from: 1,
            to: 0,
            probability: 0.008,
            gain: if energy { 1.5 } else { 0.0 },
        };
        let set = ConversionSet::new(60.0, vec![rule]).unwrap();
        rules = rules.with_conversions(Some(set)).unwrap();
    }
    rules.with_adaptation(adaptation).unwrap()
}

fn named(name: &str, rules: RuleSet) -> RuleFile {
    RuleFile {
        name: name.to_owned(),
        description: String::new(),
        rules,
    }
}

/// The adaptation with its floats as bits, so `0.0` and `-0.0` are told apart.
fn bits(rules: &RuleSet) -> Option<([u32; 5], u32)> {
    rules.adaptation().map(|a| {
        let floats = [
            a.low,
            a.high,
            a.integral_gain,
            a.proportional_gain,
            a.bias_limit,
        ];
        (floats.map(f32::to_bits), a.every)
    })
}

/// Both directions: the value survives the text, and the text survives the value.
fn assert_round_trips(file: &RuleFile) -> String {
    let text = to_toml(file);
    let back = parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
    assert_eq!(&back, file);
    assert_eq!(bits(&back.rules), bits(&file.rules));
    assert_eq!(to_toml(&back), text);
    text
}

/// The message of a failure reported by the TOML parser; checks that it names the line on
/// which `line` starts.
fn syntax_message(text: &str, line: &str) -> String {
    let error = parse(text).unwrap_err();
    assert!(matches!(error, RuleFileError::Syntax(_)), "{error:?}");
    let number = 1 + text.lines().position(|l| l.starts_with(line)).unwrap();
    let message = error.to_string();
    assert!(
        message.starts_with(&format!("TOML parse error at line {number}, column ")),
        "wanted line {number}: {message}"
    );
    message
}

/// A directory of this test's own under Cargo's scratch directory, removed when dropped.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(name: &str) -> ScratchDir {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("adaptation-{name}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        ScratchDir(path)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------------------
// Reading and writing
// ---------------------------------------------------------------------------------------

#[test]
fn a_file_with_every_table_loads_as_the_value_it_describes_and_is_written_back() {
    let file = parse(FULL).unwrap();
    assert_eq!(file.rules.adaptation(), Some(&hold()));
    assert_eq!(file, named("full", built(true, true, Some(hold()))));
    assert_eq!(to_toml(&file), FULL);
}

#[test]
fn the_adaptation_round_trips_alone_and_with_each_other_table() {
    for (conversions, energy) in [(false, false), (true, false), (false, true), (true, true)] {
        let file = named("x", built(conversions, energy, Some(hold())));
        let text = assert_round_trips(&file);
        assert_eq!(format_of(&file.rules), 4);
        assert_eq!(text.lines().nth(1), Some("format = 4"), "{text}");
        assert_eq!(text.contains("[conversion]"), conversions, "{text}");
        assert_eq!(text.contains("[energy]"), energy, "{text}");
        assert!(text.ends_with(table()), "{text}");
    }
}

#[test]
fn awkward_values_round_trip_bit_for_bit() {
    for (low, high, every, integral_gain, proportional_gain, bias_limit) in [
        (-0.0, 1.0, 1, -0.0, 0.0, -0.0),
        (
            0.0,
            f32::MIN_POSITIVE,
            u32::MAX,
            f32::MAX,
            f32::MIN_POSITIVE,
            0.0,
        ),
        (0.123_456_79, 1.0 / 3.0, 16_777_217, 1e-7, 1e20, 0.1),
        // Two neighbouring numbers: the narrowest band there is.
        (0.5, 0.5_f32.next_up(), 7, 0.06, 0.1, 2.0_f32.next_down()),
    ] {
        let adaptation = Adaptation {
            low,
            high,
            every,
            integral_gain,
            proportional_gain,
            bias_limit,
        };
        assert_round_trips(&named("awkward", built(false, false, Some(adaptation))));
    }
}

#[test]
fn a_number_may_be_an_integer_except_that_every_must_be_one() {
    let text = with(FULL, "[0.4, 0.6]", "[0, 1]");
    let text = with(&text, "integral_gain = 0.06", "integral_gain = 1");
    let text = with(&text, "proportional_gain = 0.1", "proportional_gain = 0");
    let text = with(&text, "bias_limit = 2.0", "bias_limit = 2");
    assert_eq!(
        parse(&text).unwrap().rules.adaptation(),
        Some(&Adaptation {
            low: 0.0,
            high: 1.0,
            every: 20,
            integral_gain: 1.0,
            proportional_gain: 0.0,
            bias_limit: 2.0,
        })
    );
}

// ---------------------------------------------------------------------------------------
// Formats 1 to 3
// ---------------------------------------------------------------------------------------

/// Whole expected texts, taken from [`FULL`], whose parts before the adaptation are the layout
/// of formats 1 to 3. The files recorded before format 3 (`tests/energy.rs`) pin formats 1 and
/// 2 as well.
#[test]
fn a_rule_set_without_an_adaptation_is_written_as_before() {
    let version =
        |text: &str, version: u32| with(text, "format = 4", &format!("format = {version}"));
    let format_1 = version(before(CONVERSION_START), 1);
    let format_2 = version(before(ENERGY_START), 2);
    let format_2 = with(&format_2, ", gain = 1.5", "");
    let format_2 = with(
        &format_2,
        "`gain` is the energy the converter receives.",
        "1.0 is certain.",
    );
    let format_3 = version(before(ADAPTATION_START), 3);
    for (rules, number, expected) in [
        (built(false, false, None), 1, format_1),
        (built(true, false, None), 2, format_2),
        (built(true, true, None), 3, format_3),
    ] {
        assert_eq!(format_of(&rules), number);
        assert_eq!(to_toml(&named("full", rules)), expected);
    }
}

#[test]
fn format_4_without_the_table_is_the_older_rule_set_and_is_written_back_as_such() {
    for (start, version) in [(CONVERSION_START, 1), (ADAPTATION_START, 3)] {
        let newer = before(start);
        let older = with(newer, "format = 4", &format!("format = {version}"));
        let file = parse(newer).unwrap();
        assert_eq!(file, parse(&older).unwrap());
        assert_eq!(file.rules.adaptation(), None);
        assert_eq!(to_toml(&file), older);
    }
}

#[test]
fn the_table_in_an_older_format_names_the_version_it_needs() {
    let alone = format!("{}{}", before(CONVERSION_START), table());
    for found in [1_u32, 2, 3] {
        let declared = format!("format = {found}");
        let mut texts = vec![with(&alone, "format = 4", &declared)];
        // The version comes before anything inside the table, even a value of another type.
        for value in ["3", "[1, 2]", "{ nonsense = true }"] {
            texts.push(with(
                before(CONVERSION_START),
                "format = 4",
                &format!("{declared}\nadaptation = {value}"),
            ));
        }
        for text in texts {
            let error = parse(&text).unwrap_err();
            assert!(
                matches!(
                    error,
                    RuleFileError::TableNeedsFormat { table: "adaptation", needs: 4, found: f }
                        if f == found
                ),
                "{error:?}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "the [adaptation] table needs `format = 4`, and this file declares \
                     `format = {found}`; change the `format` key to 4"
                )
            );
        }
    }
}

#[test]
fn an_older_table_that_the_format_lacks_is_reported_before_the_adaptation() {
    for (found, expected) in [(1, "conversion"), (2, "energy"), (3, "adaptation")] {
        let text = with(FULL, "format = 4", &format!("format = {found}"));
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(error, RuleFileError::TableNeedsFormat { table, .. } if table == expected),
            "{found}: {error:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// The shape of the table
// ---------------------------------------------------------------------------------------

#[test]
fn each_key_is_required() {
    for line in LINES {
        let key = line.split(' ').next().unwrap();
        let message = syntax_message(&with(FULL, line, ""), "[adaptation]");
        assert!(
            message.contains(&format!("missing field `{key}`")),
            "{message}"
        );
    }
}

#[test]
fn an_unknown_key_is_reported_with_its_line() {
    for key in ["low", "gain", "Every"] {
        let text = format!("{FULL}{key} = 1\n");
        let message = syntax_message(&text, &format!("{key} = "));
        assert!(
            message.contains(&format!("unknown field `{key}`")),
            "{message}"
        );
    }
}

#[test]
fn a_band_that_is_not_two_numbers_is_refused_with_its_line() {
    for (band, expected) in [
        ("[]", "invalid length 0"),
        ("[0.4]", "invalid length 1"),
        ("[0.4, 0.5, 0.6]", "invalid length 3"),
        ("[0.4, 0.5, 0.6, \"x\"]", "invalid length 4"),
        ("0.5", "invalid type: floating point `0.5`"),
        ("{ low = 0.4, high = 0.6 }", "invalid type: map"),
    ] {
        let text = with(FULL, "[0.4, 0.6]", band);
        let message = syntax_message(&text, "clustered_fraction");
        assert!(
            message.contains(&format!(
                "{expected}, expected an array of two numbers, [low, high]"
            )),
            "{message}"
        );
    }
    let text = with(FULL, "[0.4, 0.6]", "[0.4, \"0.6\"]");
    let message = syntax_message(&text, "clustered_fraction");
    assert!(message.contains("invalid type: string"), "{message}");
}

#[test]
fn every_must_be_an_integer_that_is_not_negative() {
    for (value, expected) in [
        ("-1", "invalid value: integer `-1`"),
        ("20.0", "invalid type: floating point `20.0`"),
        ("1.5", "invalid type: floating point `1.5`"),
        ("4294967296", "invalid value: integer `4294967296`"),
    ] {
        let text = with(FULL, "every = 20", &format!("every = {value}"));
        let message = syntax_message(&text, "every");
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn the_table_written_as_an_array_is_refused() {
    let text = with(
        before(ADAPTATION_START),
        "format = 4",
        "format = 4\nadaptation = [[0.4, 0.6], 20, 0.06, 0.1, 2.0]",
    );
    let message = syntax_message(&text, "adaptation");
    assert!(
        message.contains("invalid type: sequence, expected a table"),
        "{message}"
    );
}

// ---------------------------------------------------------------------------------------
// Values the core refuses
// ---------------------------------------------------------------------------------------

#[test]
fn values_the_core_rejects_are_reported_in_terms_of_the_file() {
    let cases = [
        (
            "[0.4, 0.6]",
            "[-0.5, 0.6]",
            "low",
            "low is -0.5; it must be in [0, 1] and not subnormal (low is the first number of \
             `clustered_fraction`)",
        ),
        (
            "[0.4, 0.6]",
            "[0.4, 1.1]",
            "high",
            "high is 1.1; it must be in [0, 1] and not subnormal (high is the second number of \
             `clustered_fraction`)",
        ),
        (
            "every = 20",
            "every = 0",
            "every",
            "every is 0; it must be at least 1",
        ),
        (
            "integral_gain = 0.06",
            "integral_gain = -0.06",
            "integral_gain",
            "integral_gain is -0.06; it must be finite, not negative and not subnormal",
        ),
        (
            "proportional_gain = 0.1",
            "proportional_gain = inf",
            "proportional_gain",
            "proportional_gain is inf; it must be finite, not negative and not subnormal",
        ),
        (
            "bias_limit = 2.0",
            "bias_limit = 2.5",
            "bias_limit",
            "bias_limit is 2.5; it must be in [0, 2] and not subnormal",
        ),
    ];
    for (from, to, name, expected) in cases {
        let error = parse(&with(FULL, from, to)).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::Invalid(SimError::InvalidAdaptation { field, .. }) if field == name
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!("[adaptation]: adaptation {expected}")
        );
    }
}

#[test]
fn an_empty_band_is_reported_in_terms_of_the_file() {
    for (band, low, high) in [("[0.6, 0.4]", "0.6", "0.4"), ("[0.5, 0.5]", "0.5", "0.5")] {
        let error = parse(&with(FULL, "[0.4, 0.6]", band)).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::Invalid(SimError::EmptyAdaptationBand { .. })
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!(
                "[adaptation]: adaptation band is empty: low is {low} and high is {high}; low < \
                 high is required (`clustered_fraction` is written [low, high])"
            )
        );
    }
}

#[test]
fn the_adaptation_is_checked_after_the_other_tables() {
    let bad = with(FULL, "every = 20", "every = 0");
    for (from, to, prefix) in [
        ("friction = 2.0", "friction = -2.0", "[params]"),
        ("drain = [1.0", "drain = [-1.0", "[energy]"),
        ("radius = 60.0", "radius = 75.5", "[conversion]"),
    ] {
        let message = parse(&with(&bad, from, to)).unwrap_err().to_string();
        assert!(message.starts_with(prefix), "{message}");
    }
}

// ---------------------------------------------------------------------------------------
// Saving and listing
// ---------------------------------------------------------------------------------------

#[test]
fn numbered_saves_keep_the_adaptation_and_the_authored_weights() {
    // `-0.0` and `0.0` are equal, so only the comparison of bits sees a lost sign.
    let signed = Adaptation {
        low: -0.0,
        ..hold()
    };
    let dir = ScratchDir::new("save");
    let sets = [
        built(false, false, Some(hold())),
        built(true, true, Some(signed)),
    ];
    for (rules, number) in sets.iter().zip(1..) {
        let (file_name, text) = render_numbered("hold", number, "kept", rules).unwrap();
        let path = save_numbered(&dir.0, "hold", "kept", rules).unwrap();
        assert_eq!(path, dir.0.join(file_name));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(text.contains("\nformat = 4\n"), "{text}");
        let back = load(&path).unwrap();
        assert_eq!(&back.rules, rules);
        assert_eq!(bits(&back.rules), bits(rules));
        assert_eq!(back.rules.matrix(), [0.5, -0.25, 0.75, 0.0]);
    }
    let listed = load_dir(&dir.0).unwrap();
    assert_eq!(listed.len(), 2);
    for ((_, loaded), rules) in listed.iter().zip(&sets) {
        assert_eq!(&loaded.as_ref().unwrap().rules, rules);
    }
}
