//! Format 2: the `[conversion]` table, through the public API.
//!
//! What is checked: which format versions are read and which one is written, the shape of the
//! table, that every value error of the core reaches the user naming `[conversion]`, and that
//! a rule set with conversions survives `to_toml`, `render_numbered`, `save_numbered` and
//! `load_dir` bit for bit.

use std::error::Error as _;
use std::fs;
use std::path::{Path, PathBuf};

use gameofme_rules::{
    FORMAT_VERSION, RuleFile, RuleFileError, format_of, load, load_dir, parse, render_numbered,
    save_numbered, to_toml,
};
use gameofme_sim::{Conversion, ConversionSet, Params, Rng, RuleSet, SimError};

const SAMPLE: &str = include_str!("../../../rules/sample.toml");

/// The format 2 example of the design (`docs/design/07-dynamic-rules.md`, section 5), as it
/// is written there: without the comment the writer puts above the matrix.
const EXAMPLE: &str = r#"# gameofme rule file. Format reference: rules/README.md
format = 2
name = "cycle"
description = "Three colours; each converts the next on contact. Weights are placeholders."

matrix = [
    [ 0.3,  0.6, -0.4],
    [-0.4,  0.3,  0.6],
    [ 0.6, -0.4,  0.3],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; 1.0 is certain.
[conversion]
radius = 20.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.2 },
    { by = 1, from = 2, to = 1, probability = 0.2 },
    { by = 2, from = 0, to = 2, probability = 0.2 },
]
"#;

/// What `to_toml` writes for the example: the same text with the writer's matrix comment.
const EXAMPLE_AS_WRITTEN: &str = r#"# gameofme rule file. Format reference: rules/README.md
format = 2
name = "cycle"
description = "Three colours; each converts the next on contact. Weights are placeholders."

# matrix[subject][other]: the force on a particle of colour `subject` (the row)
# from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].
# The number of rows is the number of colours; every row has that many entries.
matrix = [
    [ 0.3,  0.6, -0.4],
    [-0.4,  0.3,  0.6],
    [ 0.6, -0.4,  0.3],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; 1.0 is certain.
[conversion]
radius = 20.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.2 },
    { by = 1, from = 2, to = 1, probability = 0.2 },
    { by = 2, from = 0, to = 2, probability = 0.2 },
]
"#;

const RULE_0: &str = "    { by = 0, from = 1, to = 0, probability = 0.2 },\n";
const RULE_1: &str = "    { by = 1, from = 2, to = 1, probability = 0.2 },\n";
const RULE_2: &str = "    { by = 2, from = 0, to = 2, probability = 0.2 },\n";

fn rule(by: usize, from: usize, to: usize, probability: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain: 0.0,
    }
}

fn example_matrix() -> Vec<f32> {
    vec![0.3, 0.6, -0.4, -0.4, 0.3, 0.6, 0.6, -0.4, 0.3]
}

/// A three-colour rule set with default parameters and these conversions.
fn with_conversions(radius: f32, rules: Vec<Conversion>) -> RuleSet {
    RuleSet::new(3, example_matrix(), Params::default())
        .unwrap()
        .with_conversions(Some(ConversionSet::new(radius, rules).unwrap()))
        .unwrap()
}

fn example_rules() -> RuleSet {
    with_conversions(
        20.0,
        vec![rule(0, 1, 0, 0.2), rule(1, 2, 1, 0.2), rule(2, 0, 2, 0.2)],
    )
}

fn named(name: &str, rules: RuleSet) -> RuleFile {
    RuleFile {
        name: name.to_owned(),
        description: String::new(),
        rules,
    }
}

/// The example with one piece of text replaced. Panics if the text is not there exactly once,
/// so a test cannot pass by editing nothing.
fn example_with(from: &str, to: &str) -> String {
    assert_eq!(EXAMPLE.matches(from).count(), 1, "{from:?} in the example");
    EXAMPLE.replacen(from, to, 1)
}

/// The 1-based line of the first line equal to `line`.
fn line_of(text: &str, line: &str) -> usize {
    1 + text
        .lines()
        .position(|l| l == line)
        .unwrap_or_else(|| panic!("no line {line:?}"))
}

/// The message of a failure reported by the TOML parser; checks it carries the line.
fn syntax_message(text: &str, line: usize) -> String {
    let error = parse(text).unwrap_err();
    assert!(matches!(error, RuleFileError::Syntax(_)), "{error:?}");
    let message = error.to_string();
    assert!(
        message.starts_with(&format!("TOML parse error at line {line}, column ")),
        "wanted line {line}: {message}"
    );
    message
}

/// The colours of a conversion rule and its probability as bits.
type RuleBits = (usize, usize, usize, u32);

/// Every number of a rule set as bits, and every colour of its conversion rules, so `0.0`
/// and `-0.0` are told apart, which `==` does not do.
fn bits(rules: &RuleSet) -> (Vec<u32>, Option<(u32, Vec<RuleBits>)>) {
    let p = rules.params();
    let numbers = rules
        .matrix()
        .iter()
        .copied()
        .chain([
            p.r_repel,
            p.r_peak,
            p.r_attract,
            p.force_strength,
            p.friction,
            p.max_speed,
        ])
        .map(f32::to_bits)
        .collect();
    let conversions = rules.conversions().map(|set| {
        (
            set.radius().to_bits(),
            set.rules()
                .iter()
                .map(|r| (r.by, r.from, r.to, r.probability.to_bits()))
                .collect(),
        )
    });
    (numbers, conversions)
}

fn assert_same(a: &RuleFile, b: &RuleFile) {
    assert_eq!(a, b);
    assert_eq!(bits(&a.rules), bits(&b.rules));
}

/// Both directions: the value survives the text, and the text survives the value.
fn assert_round_trips(file: &RuleFile) -> String {
    let text = to_toml(file);
    let back = parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
    assert_same(&back, file);
    assert_eq!(to_toml(&back), text);
    text
}

/// A directory of this test's own under Cargo's scratch directory, removed when dropped.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(name: &str) -> ScratchDir {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("conversions-{name}"));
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
// The versions read and the version written
// ---------------------------------------------------------------------------------------

#[test]
fn format_version_is_the_newest_version_read() {
    assert_eq!(FORMAT_VERSION, 4);
    assert!(
        parse(&example_with(
            "format = 2\n",
            &format!("format = {FORMAT_VERSION}\n")
        ))
        .is_ok()
    );
    let newer = FORMAT_VERSION + 1;
    let error = parse(&example_with(
        "format = 2\n",
        &format!("format = {newer}\n"),
    ))
    .unwrap_err();
    assert!(
        matches!(error, RuleFileError::UnsupportedFormat { found } if found == newer),
        "{error:?}"
    );
}

#[test]
fn format_of_is_1_without_conversions_and_2_with_them() {
    let plain = RuleSet::new(3, example_matrix(), Params::default()).unwrap();
    assert_eq!(format_of(&plain), 1);
    assert_eq!(format_of(&example_rules()), 2);
    // Taking the conversions away again gives a format 1 value.
    assert_eq!(
        format_of(&example_rules().with_conversions(None).unwrap()),
        1
    );
    // One disabled rule is still a rule: the value needs format 2 to be written.
    assert_eq!(
        format_of(&with_conversions(0.0, vec![rule(0, 1, 0, 0.0)])),
        2
    );
    assert_eq!(format_of(&parse(SAMPLE).unwrap().rules), 1);
}

#[test]
fn the_format_key_written_is_format_of_the_rule_set() {
    for rules in [
        RuleSet::new(3, example_matrix(), Params::default()).unwrap(),
        example_rules(),
    ] {
        let text = to_toml(&named("x", rules.clone()));
        assert_eq!(
            text.lines().nth(1),
            Some(format!("format = {}", format_of(&rules)).as_str())
        );
        assert_eq!(text.matches("\nformat = ").count(), 1);
        assert_eq!(
            text.contains("[conversion]"),
            rules.conversions().is_some(),
            "{text}"
        );
    }
}

/// Every file of the library and the sample is format 1 and is written back as format 1 with
/// the same value: format 2 changed nothing for a rule set without conversions.
///
/// The entries are laid out and commented by hand, which the writer does not keep, so their
/// bytes are not expected back; the value is, bit for bit, and so is the writer's own text.
/// A file that is in the writer's layout (the sample is one) is compared byte for byte.
#[test]
fn every_file_in_the_library_is_written_back_as_format_1_with_the_same_value() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules");
    let entries = load_dir(&dir).unwrap();
    assert!(entries.len() >= 10, "{} rule files", entries.len());
    let mut statics = 0;
    for (path, loaded) in entries {
        let file = loaded.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        if file.rules.conversions().is_some() {
            // A dynamic entry is format 2; the tests below cover that writer.
            continue;
        }
        statics += 1;
        let text = fs::read_to_string(&path).unwrap();
        let written = to_toml(&file);
        assert_eq!(format_of(&file.rules), 1, "{}", path.display());
        for either in [&text, &written] {
            assert_eq!(
                either.lines().nth(1),
                Some("format = 1"),
                "{}",
                path.display()
            );
            assert!(!either.contains("\n[conversion]\n"), "{}", path.display());
        }
        // Nothing follows the six parameters.
        assert!(written.ends_with(&format!(
            "max_speed = {:?}\n",
            file.rules.params().max_speed
        )));
        // The value is kept, and written text is a fixed point: reading and writing it again
        // changes no byte.
        let back = parse(&written).unwrap();
        assert_same(&back, &file);
        assert_eq!(to_toml(&back), written, "{}", path.display());
    }
    assert!(statics >= 10, "{statics} static rule files");
    assert_eq!(to_toml(&parse(SAMPLE).unwrap()), SAMPLE);
}

#[test]
fn a_rule_set_without_conversions_is_written_exactly_as_before_format_2() {
    // Pinned text, not derived from the code under test.
    let file = RuleFile {
        name: "pair".to_owned(),
        description: "two".to_owned(),
        rules: RuleSet::new(2, vec![0.5, -1.0, 0.0, 0.25], Params::default()).unwrap(),
    };
    assert_eq!(
        to_toml(&file),
        "# gameofme rule file. Format reference: rules/README.md\n\
         format = 1\n\
         name = \"pair\"\n\
         description = \"two\"\n\
         \n\
         # matrix[subject][other]: the force on a particle of colour `subject` (the row)\n\
         # from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].\n\
         # The number of rows is the number of colours; every row has that many entries.\n\
         matrix = [\n\
         \x20   [ 0.5, -1.0],\n\
         \x20   [ 0.0, 0.25],\n\
         ]\n\
         \n\
         [params]\n\
         r_repel = 25.0\n\
         r_peak = 50.0\n\
         r_attract = 75.0\n\
         force_strength = 100.0\n\
         friction = 2.0\n\
         max_speed = 200.0\n"
    );
}

#[test]
fn a_format_2_file_without_the_table_loads_as_the_format_1_value() {
    let text = SAMPLE.replacen("format = 1\n", "format = 2\n", 1);
    assert_ne!(text, SAMPLE);
    let file = parse(&text).unwrap();
    assert_same(&file, &parse(SAMPLE).unwrap());
    assert!(file.rules.conversions().is_none());
    // The version is not stored: the value is written back as format 1.
    assert_eq!(to_toml(&file), SAMPLE);
}

#[test]
fn unsupported_versions_name_the_versions_read() {
    for found in [0_u32, 5, 6, 4_294_967_295] {
        // With the table and without it, and whatever else is wrong with the file.
        for text in [
            example_with("format = 2\n", &format!("format = {found}\n")),
            SAMPLE.replacen("format = 1\n", &format!("format = {found}\n"), 1),
            example_with(
                "format = 2\n",
                &format!("format = {found}\nbrand_new_key = 1\n"),
            ),
        ] {
            let error = parse(&text).unwrap_err();
            assert!(
                matches!(error, RuleFileError::UnsupportedFormat { found: f } if f == found),
                "{error:?}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported format {found}: the `format` key must be from 1 to 4, the \
                     versions this build reads"
                )
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// [conversion] under format 1
// ---------------------------------------------------------------------------------------

#[test]
fn the_table_in_a_format_1_file_says_it_needs_format_2() {
    let text = example_with("format = 2\n", "format = 1\n");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::TableNeedsFormat {
                table: "conversion",
                needs: 2,
                found: 1
            }
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "the [conversion] table needs `format = 2`, and this file declares `format = 1`; \
         change the `format` key to 2"
    );
    assert_eq!(
        error.one_line(Path::new("old.toml")),
        format!("old.toml: {error}")
    );
    assert!(error.source().is_none());
}

#[test]
fn the_version_is_reported_before_anything_inside_the_table() {
    // Each of these would be a shape or value error under format 2.
    let broken = [
        example_with("radius = 20.0\n", ""),
        example_with("radius = 20.0", "raduis = 20.0"),
        example_with("radius = 20.0", "radius = -1.0"),
        example_with(RULE_0, "    { by = 0 },\n"),
        EXAMPLE.split("[conversion]").next().unwrap().to_owned() + "[conversion]\n",
        // Not a table at all: the key is still the one format 1 does not have.
        EXAMPLE.split("[conversion]").next().unwrap().replacen(
            "matrix = [",
            "conversion = 3\nmatrix = [",
            1,
        ),
        // And so would this unknown key at the top.
        example_with("name = \"cycle\"\n", "name = \"cycle\"\nextra = 1\n"),
    ];
    for text in broken {
        let text = text.replacen("format = 2\n", "format = 1\n", 1);
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(error, RuleFileError::TableNeedsFormat { .. }),
            "{error:?}\n{text}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// The example
// ---------------------------------------------------------------------------------------

#[test]
fn the_design_example_parses_to_the_value_built_in_code() {
    let file = parse(EXAMPLE).unwrap();
    assert_eq!(file.name, "cycle");
    assert_eq!(
        file.description,
        "Three colours; each converts the next on contact. Weights are placeholders."
    );
    assert_eq!(bits(&file.rules), bits(&example_rules()));
    assert_eq!(file.rules, example_rules());

    let set = file.rules.conversions().unwrap();
    assert_eq!(set.radius(), 20.0);
    assert_eq!(
        set.rules(),
        &[rule(0, 1, 0, 0.2), rule(1, 2, 1, 0.2), rule(2, 0, 2, 0.2)]
    );
    assert_eq!(file.rules.colours(), 3);
    assert_eq!(file.rules.matrix(), example_matrix().as_slice());
    assert_eq!(file.rules.params(), &Params::default());
}

#[test]
fn the_design_example_round_trips_and_is_written_in_its_layout() {
    let file = parse(EXAMPLE).unwrap();
    let text = assert_round_trips(&file);
    assert_eq!(text, EXAMPLE_AS_WRITTEN);
    // The writer's text differs from the design's only by the comment above the matrix.
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            !line.starts_with("# matrix[")
                && !line.starts_with("# from a neighbour")
                && !line.starts_with("# The number of rows")
        })
        .collect();
    assert_eq!(kept, EXAMPLE.lines().collect::<Vec<_>>());
    // One rule per line.
    assert_eq!(
        text.lines()
            .filter(|l| l.starts_with("    { by = "))
            .count(),
        3
    );
}

#[test]
fn the_example_loads_from_a_file() {
    let dir = ScratchDir::new("load");
    let path = dir.0.join("cycle.toml");
    fs::write(&path, EXAMPLE).unwrap();
    assert_same(&load(&path).unwrap(), &parse(EXAMPLE).unwrap());
}

// ---------------------------------------------------------------------------------------
// Accepted variations
// ---------------------------------------------------------------------------------------

#[test]
fn integers_are_accepted_for_the_radius_and_the_probability() {
    let text = example_with("radius = 20.0", "radius = 20").replace("= 0.2 }", "= 1 }");
    let set = parse(&text).unwrap().rules;
    let set = set.conversions().unwrap();
    assert_eq!(set.radius(), 20.0);
    assert!(set.rules().iter().all(|r| r.probability == 1.0));
}

#[test]
fn other_toml_spellings_of_the_table_load_the_same_value() {
    let head = EXAMPLE.split("# A particle of colour").next().unwrap();
    let spellings = [
        // Array-of-tables headers.
        "[conversion]\nradius = 20.0\n\
         [[conversion.rules]]\nby = 0\nfrom = 1\nto = 0\nprobability = 0.2\n\
         [[conversion.rules]]\nby = 1\nfrom = 2\nto = 1\nprobability = 0.2\n\
         [[conversion.rules]]\nby = 2\nfrom = 0\nto = 2\nprobability = 0.2\n",
        // Keys in another order, on one line.
        "[conversion]\nrules = [{ probability = 0.2, to = 0, from = 1, by = 0 }, \
         { by = 1, from = 2, to = 1, probability = 0.2 }, \
         { by = 2, from = 0, to = 2, probability = 0.2 }]\nradius = 20.0\n",
    ];
    for tail in spellings {
        let file = parse(&format!("{head}{tail}")).unwrap();
        assert_same(&file, &parse(EXAMPLE).unwrap());
        assert_eq!(to_toml(&file), EXAMPLE_AS_WRITTEN);
    }
}

#[test]
fn the_order_of_the_rules_is_kept() {
    let text = example_with(
        &format!("{RULE_0}{RULE_1}{RULE_2}"),
        &format!("{RULE_2}{RULE_0}{RULE_1}"),
    );
    let file = parse(&text).unwrap();
    assert_eq!(
        file.rules.conversions().unwrap().rules(),
        &[rule(2, 0, 2, 0.2), rule(0, 1, 0, 0.2), rule(1, 2, 1, 0.2)]
    );
    assert_ne!(file.rules, example_rules());
    let written = assert_round_trips(&file);
    assert!(
        written.contains(&format!("{RULE_2}{RULE_0}{RULE_1}")),
        "{written}"
    );
}

#[test]
fn a_colour_may_convert_its_own_kind_and_a_radius_may_equal_r_attract_or_zero() {
    for (radius, shown) in [(75.0, "75.0"), (0.0, "0.0")] {
        let text = example_with("radius = 20.0", &format!("radius = {shown}")).replace(
            RULE_0,
            "    { by = 1, from = 1, to = 0, probability = 0.2 },\n",
        );
        let file = parse(&text).unwrap();
        let set = file.rules.conversions().unwrap();
        assert_eq!(set.radius(), radius);
        assert_eq!(set.rules()[0], rule(1, 1, 0, 0.2));
        assert_round_trips(&file);
    }
}

// ---------------------------------------------------------------------------------------
// Round trips
// ---------------------------------------------------------------------------------------

#[test]
fn round_trip_for_awkward_probabilities_and_radii() {
    let below_one = f32::from_bits(1.0_f32.to_bits() - 1);
    // The one positive `f32` whose shortest text narrows to its neighbour when read as `f64`
    // (see `rule_files.rs`).
    let awkward = f32::from_bits(0x15ae_43fd);
    let probabilities = [
        0.1,
        1e-6,
        1.0,
        0.0,
        0.2,
        1.0 / 3.0,
        2.0 / 3.0,
        below_one,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
        awkward,
        0.999_999,
        1.5e-30,
        0.5,
    ];
    let radii = [
        20.0,
        0.0,
        75.0,
        f32::from_bits(75.0_f32.to_bits() - 1),
        19.123_457,
        std::f32::consts::PI,
        1.0 / 3.0,
        f32::MIN_POSITIVE,
        awkward,
        1e-7,
        12.345_679,
    ];
    for radius in radii {
        // One rule per probability, each with its own (by, from) pair, over 16 colours.
        let rules: Vec<Conversion> = probabilities
            .iter()
            .enumerate()
            .map(|(i, p)| rule(i, i + 1, i, *p))
            .collect();
        let rule_set = RuleSet::new(16, vec![0.0; 256], Params::default())
            .unwrap()
            .with_conversions(Some(ConversionSet::new(radius, rules).unwrap()))
            .unwrap();
        let text = assert_round_trips(&named("awkward", rule_set));
        assert_eq!(
            text.lines()
                .filter(|l| l.starts_with("    { by = "))
                .count(),
            probabilities.len()
        );
    }
    // The texts the writer chooses for the values the task names.
    let text = to_toml(&named(
        "texts",
        with_conversions(
            19.123_457,
            vec![
                rule(0, 1, 0, 0.1),
                rule(1, 2, 1, 1e-6),
                rule(2, 0, 2, 1.0),
                rule(0, 2, 1, 0.0),
            ],
        ),
    ));
    for line in [
        "radius = 19.123457",
        "    { by = 0, from = 1, to = 0, probability = 0.1 },",
        "    { by = 1, from = 2, to = 1, probability = 1e-6 },",
        "    { by = 2, from = 0, to = 2, probability = 1.0 },",
        "    { by = 0, from = 2, to = 1, probability = 0.0 },",
    ] {
        assert_eq!(
            text.lines().filter(|l| *l == line).count(),
            1,
            "{line}\n{text}"
        );
    }
}

/// Negative zero is kept, as it is for a weight and a parameter: the core accepts `-0.0` for
/// the radius and for a probability, the writer spells it `-0.0`, and the reader gives the
/// same bits back. The core's `==` calls the two zeros equal, so the comparison is by bits.
#[test]
fn negative_zero_is_kept_for_the_radius_and_a_probability() {
    let rules = with_conversions(-0.0, vec![rule(0, 1, 0, -0.0), rule(1, 2, 1, 0.0)]);
    let file = named("negative-zero", rules);
    let text = assert_round_trips(&file);
    assert!(text.contains("\nradius = -0.0\n"), "{text}");
    assert!(text.contains("to = 0, probability = -0.0 }"), "{text}");
    assert!(text.contains("to = 1, probability = 0.0 }"), "{text}");

    let back = parse(&text).unwrap();
    let set = back.rules.conversions().unwrap();
    assert_eq!(set.radius().to_bits(), (-0.0_f32).to_bits());
    assert_eq!(set.rules()[0].probability.to_bits(), (-0.0_f32).to_bits());
    assert_eq!(set.rules()[1].probability.to_bits(), 0.0_f32.to_bits());

    // `==` cannot tell the two apart; the bits can.
    let positive = named(
        "negative-zero",
        with_conversions(0.0, vec![rule(0, 1, 0, 0.0), rule(1, 2, 1, 0.0)]),
    );
    assert_eq!(file, positive);
    assert_ne!(bits(&file.rules), bits(&positive.rules));
    assert_ne!(to_toml(&file), to_toml(&positive));

    // The same holds for the text a person writes.
    let typed = example_with("radius = 20.0", "radius = -0.0").replace("= 0.2 }", "= -0.0 }");
    let typed = parse(&typed).unwrap();
    let set = typed.rules.conversions().unwrap();
    assert_eq!(set.radius().to_bits(), (-0.0_f32).to_bits());
    assert!(
        set.rules()
            .iter()
            .all(|r| r.probability.to_bits() == (-0.0_f32).to_bits())
    );
}

#[test]
fn round_trip_for_many_random_conversion_sets() {
    let mut rng = Rng::new(7_007);
    for case in 0..300 {
        let colours = 1 + rng.next_below(12) as usize;
        let params = Params::default();
        let plain = RuleSet::random(colours, params, &mut rng).unwrap();
        // Every (by, from) pair at most once, in a shuffled order of visits.
        let mut rules = Vec::new();
        for by in 0..colours {
            for from in 0..colours {
                if colours == 1 || rng.next_below(3) != 0 {
                    continue;
                }
                let to = (from + 1 + rng.next_below(colours as u32 - 1) as usize) % colours;
                // Raw bits, so probabilities of every exponent appear.
                let probability = loop {
                    let p = f32::from_bits((rng.next_u64() >> 32) as u32);
                    if (0.0..=1.0).contains(&p) {
                        break p;
                    }
                };
                rules.insert(
                    rng.next_below(rules.len() as u32 + 1) as usize,
                    rule(by, from, to, probability),
                );
            }
        }
        let radius = rng.next_f32() * params.r_attract;
        let rule_set = match ConversionSet::new(radius, rules) {
            Ok(set) => plain.with_conversions(Some(set)).unwrap(),
            Err(SimError::NoConversions) => plain,
            Err(other) => panic!("case {case}: {other}"),
        };
        let file = named("random", rule_set);
        let text = assert_round_trips(&file);
        assert_eq!(
            text.lines().nth(1).unwrap(),
            format!("format = {}", format_of(&file.rules))
        );
    }
}

#[test]
fn round_trip_for_256_colours_and_a_long_list() {
    // Every colour converts the next: 256 rules.
    let rules: Vec<Conversion> = (0..256).map(|c| rule(c, (c + 1) % 256, c, 0.25)).collect();
    let rule_set = RuleSet::random(256, Params::default(), &mut Rng::new(256))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(30.0, rules).unwrap()))
        .unwrap();
    let text = assert_round_trips(&named("many", rule_set));
    assert!(text.contains("    { by = 255, from = 0, to = 255, probability = 0.25 },\n"));
    assert!(text.ends_with("]\n"));
}

// ---------------------------------------------------------------------------------------
// Shape errors: reported by the parser with a line
// ---------------------------------------------------------------------------------------

#[test]
fn unknown_key_in_the_table_is_reported_with_its_line() {
    let text = example_with("radius = 20.0\n", "radius = 20.0\nraduis = 20.0\n");
    let message = syntax_message(&text, line_of(&text, "raduis = 20.0"));
    assert!(message.contains("unknown field `raduis`"), "{message}");
    assert!(
        message.contains("`radius`"),
        "lists the valid keys: {message}"
    );
    assert!(
        message.contains("`rules`"),
        "lists the valid keys: {message}"
    );
}

#[test]
fn unknown_key_in_a_rule_is_reported_with_its_line() {
    let bad = "    { by = 1, from = 2, to = 1, probability = 0.2, chance = 3 },";
    let text = example_with(RULE_1, &format!("{bad}\n"));
    let message = syntax_message(&text, line_of(&text, bad));
    assert!(message.contains("unknown field `chance`"), "{message}");
    for key in ["`by`", "`from`", "`to`", "`probability`", "`gain`"] {
        assert!(message.contains(key), "lists the valid keys: {message}");
    }
}

#[test]
fn a_missing_radius_or_rules_key_is_reported_by_name() {
    let table = line_of(EXAMPLE, "[conversion]");
    let message = syntax_message(&example_with("radius = 20.0\n", ""), table);
    assert!(message.contains("missing field `radius`"), "{message}");

    let without_rules = EXAMPLE.split("rules = [").next().unwrap();
    let message = syntax_message(without_rules, table);
    assert!(message.contains("missing field `rules`"), "{message}");

    // An empty table lacks both; the first is named.
    let empty = EXAMPLE.split("radius = 20.0").next().unwrap();
    let message = syntax_message(empty, table);
    assert!(message.contains("missing field `radius`"), "{message}");
}

#[test]
fn each_missing_key_of_a_rule_is_reported_by_name_at_the_rule() {
    for (key, rest) in [
        ("by", "from = 2, to = 1, probability = 0.2"),
        ("from", "by = 1, to = 1, probability = 0.2"),
        ("to", "by = 1, from = 2, probability = 0.2"),
        ("probability", "by = 1, from = 2, to = 1"),
    ] {
        let bad = format!("    {{ {rest} }},");
        let text = example_with(RULE_1, &format!("{bad}\n"));
        let message = syntax_message(&text, line_of(&text, &bad));
        assert!(
            message.contains(&format!("missing field `{key}`")),
            "{key}: {message}"
        );
    }
}

#[test]
fn values_of_the_wrong_type_are_reported_with_their_line() {
    let cases = [
        ("radius = 20.0", "radius = \"20\"", "invalid type: string"),
        ("radius = 20.0", "radius = [20.0]", "invalid type: sequence"),
        ("radius = 20.0", "radius = true", "invalid type: boolean"),
    ];
    for (from, to, part) in cases {
        let text = example_with(from, to);
        let message = syntax_message(&text, line_of(&text, to));
        assert!(message.contains(part), "{to}: {message}");
    }

    let rule_cases = [
        (
            "by = \"red\", from = 2, to = 1, probability = 0.2",
            "invalid type: string \"red\"",
        ),
        (
            "by = 1.0, from = 2, to = 1, probability = 0.2",
            "invalid type: floating point",
        ),
        (
            "by = 1, from = 2.5, to = 1, probability = 0.2",
            "invalid type: floating point",
        ),
        (
            "by = 1, from = 2, to = true, probability = 0.2",
            "invalid type: boolean",
        ),
        (
            "by = 1, from = 2, to = 1, probability = \"often\"",
            "invalid type: string \"often\"",
        ),
    ];
    for (rest, part) in rule_cases {
        let bad = format!("    {{ {rest} }},");
        let text = example_with(RULE_1, &format!("{bad}\n"));
        let message = syntax_message(&text, line_of(&text, &bad));
        assert!(message.contains(part), "{rest}: {message}");
    }

    // The list is not a list, a rule is not a table, the table is not a table.
    let text = example_with(
        &format!("rules = [\n{RULE_0}{RULE_1}{RULE_2}]\n"),
        "rules = 3\n",
    );
    let message = syntax_message(&text, line_of(&text, "rules = 3"));
    assert!(message.contains("expected a sequence"), "{message}");

    let text = example_with(RULE_1, "    [1, 2, 1, 0.2],\n");
    let message = syntax_message(&text, line_of(&text, "    [1, 2, 1, 0.2],"));
    assert!(
        message.contains("invalid type: sequence, expected a table"),
        "a rule's keys must be named: {message}"
    );
    let text = EXAMPLE
        .split("# A particle of colour")
        .next()
        .unwrap()
        .to_owned();
    let text = text.replacen(
        "matrix = [",
        "conversion = [20.0, [{ by = 0, from = 1, to = 0, probability = 0.2 }]]\nmatrix = [",
        1,
    );
    let message = syntax_message(&text, 6);
    assert!(
        message.contains("invalid type: sequence, expected a table"),
        "{message}"
    );

    let text = EXAMPLE.split("[conversion]").next().unwrap().to_owned();
    let text = text.replacen("[params]", "conversion = 20.0\n\n[params]", 1);
    syntax_message(&text, line_of(&text, "conversion = 20.0"));
}

/// An integer that does not fit is an error that names it, never a panic or a wrapped value.
#[test]
fn colours_that_do_not_fit_are_errors_and_never_wrap() {
    // Negative: not a `usize`. Reported by the parser with the line and the value.
    for key in ["by", "from", "to"] {
        for literal in ["-1", "-9223372036854775808"] {
            let fields: Vec<String> = [("by", "1"), ("from", "2"), ("to", "1")]
                .iter()
                .map(|(k, v)| format!("{k} = {}", if *k == key { literal } else { v }))
                .collect();
            let bad = format!("    {{ {}, probability = 0.2 }},", fields.join(", "));
            let text = example_with(RULE_1, &format!("{bad}\n"));
            let message = syntax_message(&text, line_of(&text, &bad));
            assert!(
                message.contains(&format!("invalid value: integer `{literal}`")),
                "{key} = {literal}: {message}"
            );
            assert!(message.contains("expected usize"), "{message}");
        }
    }

    // Beyond a 64-bit integer: refused by the parser, with the line.
    for literal in ["18446744073709551616", "99999999999999999999999999"] {
        let bad = format!("    {{ by = {literal}, from = 2, to = 1, probability = 0.2 }},");
        let text = example_with(RULE_1, &format!("{bad}\n"));
        syntax_message(&text, line_of(&text, &bad));
    }

    // Large but an integer: the value reaches the core whole and is named whole. 256 and
    // 4294967296 would be colour 0 if the value were cut to a byte or to 32 bits.
    let mut literals = vec!["3", "255", "256", "300", "65536"];
    if cfg!(target_pointer_width = "64") {
        literals.extend(["4294967296", "9223372036854775807"]);
    }
    for literal in literals {
        for (key, index) in [("by", 0), ("from", 1), ("to", 2)] {
            let mut values = ["1", "2", "1"];
            values[index] = literal;
            let bad = format!(
                "    {{ by = {}, from = {}, to = {}, probability = 0.2 }},",
                values[0], values[1], values[2]
            );
            let text = example_with(RULE_1, &format!("{bad}\n"));
            let error = parse(&text).unwrap_err();
            assert!(
                matches!(
                    &error,
                    RuleFileError::Invalid(SimError::ConversionColourOutOfRange {
                        rule: 1,
                        field,
                        value,
                        colours: 3,
                    }) if *field == key && value.to_string() == literal
                ),
                "{key} = {literal}: {error:?}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "[conversion]: conversion rule 1: {key} is {literal}; with 3 colours it \
                     must be below 3 (rules and colours count from 0)"
                )
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// Value errors from the core: each names the [conversion] table
// ---------------------------------------------------------------------------------------

#[test]
fn a_bad_radius_names_the_table_and_the_value() {
    for (literal, shown) in [
        ("-1.5", "-1.5"),
        ("nan", "NaN"),
        ("inf", "inf"),
        ("-inf", "-inf"),
        ("1e-40", "1e-40"),
        ("1e300", "inf"),
    ] {
        let text = example_with("radius = 20.0", &format!("radius = {literal}"));
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::Invalid(SimError::InvalidContactRadius {
                    r_attract: None,
                    ..
                })
            ),
            "{literal}: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!(
                "[conversion]: conversion radius is {shown}; it must be finite, not negative \
                 and not subnormal"
            )
        );
    }
}

#[test]
fn a_radius_above_r_attract_names_the_table_and_both_values() {
    let text = example_with("radius = 20.0", "radius = 75.5");
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::InvalidContactRadius {
                value: 75.5,
                r_attract: Some(75.0)
            })
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "[conversion]: conversion radius is 75.5; it must be at most r_attract, which is 75.0"
    );
    // Exactly r_attract is allowed.
    assert!(parse(&example_with("radius = 20.0", "radius = 75.0")).is_ok());
}

#[test]
fn an_empty_list_of_rules_names_the_table_and_says_what_to_do() {
    let text = example_with(
        &format!("rules = [\n{RULE_0}{RULE_1}{RULE_2}]\n"),
        "rules = []\n",
    );
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(error, RuleFileError::Invalid(SimError::NoConversions)),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "[conversion]: the list of conversion rules is empty; a rule set without conversions \
         has no conversion set; give `rules` at least one rule, or leave the table out"
    );
}

#[test]
fn a_colour_out_of_range_names_the_table_the_rule_and_the_key() {
    for (key, bad) in [
        ("by", "    { by = 3, from = 0, to = 2, probability = 0.2 },"),
        (
            "from",
            "    { by = 2, from = 3, to = 2, probability = 0.2 },",
        ),
        ("to", "    { by = 2, from = 0, to = 3, probability = 0.2 },"),
    ] {
        let text = example_with(RULE_2, &format!("{bad}\n"));
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                &error,
                RuleFileError::Invalid(SimError::ConversionColourOutOfRange {
                    rule: 2,
                    field,
                    value: 3,
                    colours: 3
                }) if *field == key
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!(
                "[conversion]: conversion rule 2: {key} is 3; with 3 colours it must be below \
                 3 (rules and colours count from 0)"
            )
        );
    }
}

#[test]
fn a_rule_without_effect_names_the_table_and_the_rule() {
    let text = example_with(
        RULE_1,
        "    { by = 1, from = 2, to = 2, probability = 0.2 },\n",
    );
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::ConversionWithoutEffect { rule: 1 })
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "[conversion]: conversion rule 1: from and to are the same colour, so the rule would \
         change nothing"
    );
}

#[test]
fn a_bad_probability_names_the_table_the_rule_and_the_value() {
    for (literal, shown) in [
        ("1.5", "1.5"),
        ("-0.25", "-0.25"),
        ("1.0000002", "1.0000002"),
        ("nan", "NaN"),
        ("inf", "inf"),
        ("2", "2.0"),
    ] {
        let text = example_with(
            RULE_2,
            &format!("    {{ by = 2, from = 0, to = 2, probability = {literal} }},\n"),
        );
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::Invalid(SimError::InvalidProbability { rule: 2, .. })
            ),
            "{literal}: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!(
                "[conversion]: conversion rule 2: probability is {shown}; it must be in [0, 1]"
            )
        );
    }
    // The ends of the range are allowed.
    for literal in ["0", "0.0", "1", "1.0"] {
        let text = EXAMPLE.replace("= 0.2 }", &format!("= {literal} }}"));
        assert!(parse(&text).is_ok(), "{literal}");
    }
}

#[test]
fn a_duplicate_pair_names_the_table_and_both_rules() {
    // Rule 2 repeats rule 0's (by, from) with another `to` and probability.
    let text = example_with(
        RULE_2,
        "    { by = 0, from = 1, to = 2, probability = 0.9 },\n",
    );
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::Invalid(SimError::DuplicateConversion { rule: 2, first: 0 })
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "[conversion]: conversion rule 2 has the same by and from as rule 0; a pair may have \
         one rule"
    );
}

#[test]
fn conversion_errors_keep_the_core_error_as_their_source_and_fit_on_one_line() {
    let cases = [
        example_with("radius = 20.0", "radius = -1.0"),
        example_with("radius = 20.0", "radius = 80.0"),
        example_with(
            &format!("rules = [\n{RULE_0}{RULE_1}{RULE_2}]\n"),
            "rules = []\n",
        ),
        example_with(
            RULE_2,
            "    { by = 9, from = 0, to = 2, probability = 0.2 },\n",
        ),
        example_with(
            RULE_2,
            "    { by = 2, from = 0, to = 0, probability = 0.2 },\n",
        ),
        example_with(
            RULE_2,
            "    { by = 2, from = 0, to = 2, probability = 7.0 },\n",
        ),
        example_with(
            RULE_2,
            "    { by = 0, from = 1, to = 2, probability = 0.2 },\n",
        ),
    ];
    for text in cases {
        let error = parse(&text).unwrap_err();
        let message = error.to_string();
        assert!(message.starts_with("[conversion]: "), "{message}");
        let source = error.source().expect("the core's error").to_string();
        assert!(message.contains(&source), "{message:?} lacks {source:?}");
        assert_eq!(
            error.one_line(Path::new("some dir/cycle.toml")),
            format!("some dir/cycle.toml: {message}")
        );
        assert_eq!(message.lines().count(), 1, "{message}");
    }
}

#[test]
fn the_first_problem_is_reported_in_a_fixed_order() {
    let bad_weight = |text: String| text.replacen("[-0.4,  0.3,  0.6]", "[-0.4,  0.3,  1.5]", 1);
    let bad_param = |text: String| text.replacen("friction = 2.0", "friction = -1.0", 1);
    let bad_radius = |text: String| text.replacen("radius = 20.0", "radius = -1.0", 1);
    let far_radius = |text: String| text.replacen("radius = 20.0", "radius = 80.0", 1);
    let no_effect = |text: String| text.replacen("from = 1, to = 0", "from = 1, to = 1", 1);
    let bad_probability =
        |text: String| text.replacen("to = 1, probability = 0.2", "to = 1, probability = 3.0", 1);
    let out_of_range = |text: String| text.replacen("by = 2, from = 0", "by = 7, from = 0", 1);
    let all = || EXAMPLE.to_owned();

    // The matrix and the parameters come before the table.
    let message = parse(&bad_radius(bad_param(bad_weight(all()))))
        .unwrap_err()
        .to_string();
    assert!(
        message.starts_with("matrix row 1, column 2 is 1.5"),
        "{message}"
    );
    let message = parse(&bad_radius(bad_param(all())))
        .unwrap_err()
        .to_string();
    assert!(
        message.starts_with("[params]: parameter friction"),
        "{message}"
    );

    // Inside the table: the radius on its own, then the rules in list order, then the
    // colours against the colour count, then the radius against r_attract.
    let message = parse(&bad_radius(no_effect(out_of_range(all()))))
        .unwrap_err()
        .to_string();
    assert!(message.contains("conversion radius is -1.0"), "{message}");
    let message = parse(&far_radius(no_effect(bad_probability(out_of_range(all())))))
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("conversion rule 0: from and to"),
        "{message}"
    );
    let message = parse(&far_radius(bad_probability(out_of_range(all()))))
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("conversion rule 1: probability is 3.0"),
        "{message}"
    );
    let message = parse(&far_radius(out_of_range(all())))
        .unwrap_err()
        .to_string();
    assert!(message.contains("conversion rule 2: by is 7"), "{message}");
    let message = parse(&far_radius(all())).unwrap_err().to_string();
    assert!(message.contains("at most r_attract"), "{message}");

    // A shape error anywhere comes before every value error.
    let text = bad_weight(all()).replacen("radius = 20.0", "raduis = 20.0", 1);
    assert!(matches!(
        parse(&text).unwrap_err(),
        RuleFileError::Syntax(_)
    ));
}

// ---------------------------------------------------------------------------------------
// render_numbered, save_numbered and load_dir
// ---------------------------------------------------------------------------------------

#[test]
fn render_numbered_carries_the_conversions() {
    let rules = example_rules();
    let (name, text) = render_numbered("cycle", 4, "saved", &rules).unwrap();
    assert_eq!(name, "cycle-004.toml");
    assert_eq!(
        text,
        to_toml(&RuleFile {
            name: "cycle-004".to_owned(),
            description: "saved".to_owned(),
            rules: rules.clone(),
        })
    );
    assert!(text.contains("\nformat = 2\n"), "{text}");
    assert!(text.contains(&format!(
        "[conversion]\nradius = 20.0\nrules = [\n{RULE_0}{RULE_1}{RULE_2}]\n"
    )));
    let back = parse(&text).unwrap();
    assert_eq!(back.name, "cycle-004");
    assert_eq!(bits(&back.rules), bits(&rules));

    // Without conversions the same call still gives a format 1 file.
    let plain = rules.with_conversions(None).unwrap();
    let (_, text) = render_numbered("cycle", 4, "saved", &plain).unwrap();
    assert!(text.contains("\nformat = 1\n"), "{text}");
    assert!(!text.contains("conversion"), "{text}");
}

#[test]
fn render_numbered_keeps_negative_zero_in_the_conversions() {
    // The read-back check inside `render_numbered` compares bits, so this is not refused.
    let rules = with_conversions(-0.0, vec![rule(0, 1, 0, -0.0)]);
    let (_, text) = render_numbered("zero", 1, "", &rules).unwrap();
    assert_eq!(bits(&parse(&text).unwrap().rules), bits(&rules));
}

#[test]
fn save_numbered_carries_the_conversions() {
    let dir = ScratchDir::new("save");
    let rules = with_conversions(
        19.123_457,
        vec![
            rule(0, 1, 0, 0.1),
            rule(1, 2, 1, 1e-6),
            rule(2, 0, 2, 1.0),
            rule(1, 1, 2, 0.0),
        ],
    );
    let path = save_numbered(&dir.0, "cycle", "kept", &rules).unwrap();
    assert_eq!(path, dir.0.join("cycle-001.toml"));

    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text, render_numbered("cycle", 1, "kept", &rules).unwrap().1);
    let loaded = load(&path).unwrap();
    assert_eq!(loaded.name, "cycle-001");
    assert_eq!(loaded.description, "kept");
    assert_eq!(bits(&loaded.rules), bits(&rules));
    assert_eq!(loaded.rules, rules);

    // A second save takes the next number and holds the same rules.
    let second = save_numbered(&dir.0, "cycle", "kept", &rules).unwrap();
    assert_eq!(second, dir.0.join("cycle-002.toml"));
    assert_eq!(bits(&load(&second).unwrap().rules), bits(&rules));
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn load_dir_loads_a_directory_of_both_versions() {
    let dir = ScratchDir::new("mixed");
    fs::write(dir.0.join("a-sample.toml"), SAMPLE).unwrap();
    fs::write(dir.0.join("b-cycle.toml"), EXAMPLE).unwrap();
    // Format 2 without the table.
    fs::write(
        dir.0.join("c-two.toml"),
        SAMPLE.replacen("format = 1\n", "format = 2\n", 1),
    )
    .unwrap();
    // The table under format 1, and a version from the future: each fails on its own.
    fs::write(
        dir.0.join("d-old.toml"),
        example_with("format = 2\n", "format = 1\n"),
    )
    .unwrap();
    fs::write(
        dir.0.join("e-future.toml"),
        example_with("format = 2\n", "format = 5\n"),
    )
    .unwrap();
    save_numbered(&dir.0, "f-saved", "", &example_rules()).unwrap();

    let entries = load_dir(&dir.0).unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|(path, _)| path.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "a-sample.toml",
            "b-cycle.toml",
            "c-two.toml",
            "d-old.toml",
            "e-future.toml",
            "f-saved-001.toml"
        ]
    );
    let loaded = |index: usize| entries[index].1.as_ref().unwrap();
    assert_same(loaded(0), &parse(SAMPLE).unwrap());
    assert_same(loaded(1), &parse(EXAMPLE).unwrap());
    assert_same(loaded(2), &parse(SAMPLE).unwrap());
    assert!(
        matches!(
            entries[3].1,
            Err(RuleFileError::TableNeedsFormat {
                needs: 2,
                found: 1,
                ..
            })
        ),
        "{:?}",
        entries[3].1
    );
    assert!(
        matches!(
            entries[4].1,
            Err(RuleFileError::UnsupportedFormat { found: 5 })
        ),
        "{:?}",
        entries[4].1
    );
    assert_eq!(bits(&loaded(5).rules), bits(&example_rules()));
    assert_eq!(
        entries
            .iter()
            .filter_map(|(_, loaded)| loaded.as_ref().ok())
            .map(|file| format_of(&file.rules))
            .collect::<Vec<_>>(),
        [1, 2, 1, 2]
    );
}
